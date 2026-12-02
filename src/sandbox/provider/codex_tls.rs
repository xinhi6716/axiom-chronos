use super::{copy_input, launch_error, Stage};
use crate::base::Res;
use std::{env, ffi::CStr, io, path::Path, process::Command, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{CRYPT_E_NOT_FOUND, ERROR_FILE_NOT_FOUND},
    Security::Cryptography::{
        CertCloseStore, CertEnumCertificatesInStore, CertFindCertificateInStore,
        CertFreeCertificateContext, CertGetEnhancedKeyUsage, CertOpenStore, CertVerifyTimeValidity,
        CryptBinaryToStringA, CERT_CONTEXT, CERT_FIND_EXISTING, CERT_STORE_OPEN_EXISTING_FLAG,
        CERT_STORE_PROV_SYSTEM_W, CERT_STORE_READONLY_FLAG, CERT_SYSTEM_STORE_CURRENT_USER,
        CRYPT_STRING_BASE64HEADER, CTL_USAGE, HCERTSTORE, X509_ASN_ENCODING,
    },
};

pub(super) fn configure(stage: &mut Stage, command: &mut Command, runtime: &Path) -> Res<()> {
    let path = runtime.join("codex-ca.pem");
    let configured = ["CODEX_CA_CERTIFICATE", "SSL_CERT_FILE"]
        .into_iter()
        .find_map(|key| env::var_os(key).filter(|value| !value.is_empty()));
    if let Some(configured) = configured {
        copy_input(stage, Path::new(&configured), &path)?;
    } else {
        // Codex 0.170 selects rustls when a CA bundle is configured. Its native
        // HTTP TLS backend fails in a less-privileged AppContainer.
        let roots = trusted_roots().map_err(|error| {
            launch_error(io::Error::other(format!(
                "could not stage Windows TLS trust for Codex: {error}"
            )))
        })?;
        stage.copy(roots.as_slice(), &path)?;
    }
    command.env("CODEX_CA_CERTIFICATE", path);
    Ok(())
}

struct Store(HCERTSTORE);

impl Store {
    fn open(name: &str) -> io::Result<Self> {
        let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
        let store = unsafe {
            CertOpenStore(
                CERT_STORE_PROV_SYSTEM_W,
                0,
                0,
                CERT_SYSTEM_STORE_CURRENT_USER
                    | CERT_STORE_READONLY_FLAG
                    | CERT_STORE_OPEN_EXISTING_FLAG,
                wide.as_ptr().cast(),
            )
        };
        if store.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(store))
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        unsafe { CertCloseStore(self.0, 0) };
    }
}

struct Certificate(*mut CERT_CONTEXT);

impl Drop for Certificate {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CertFreeCertificateContext(self.0) };
        }
    }
}

fn trusted_roots() -> io::Result<Vec<u8>> {
    let roots = Store::open("ROOT")?;
    let disallowed = match Store::open("Disallowed") {
        Ok(store) => Some(store),
        Err(error) if error.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) => None,
        Err(error) => return Err(error),
    };
    let mut cert = Certificate(null_mut());
    let mut bundle = Vec::new();
    loop {
        // The enumeration call releases the preceding context.
        cert.0 = unsafe { CertEnumCertificatesInStore(roots.0, cert.0) };
        if cert.0.is_null() {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(CRYPT_E_NOT_FOUND) {
                return Err(error);
            }
            break;
        }
        if unsafe { CertVerifyTimeValidity(null_mut(), (*cert.0).pCertInfo) } != 0
            || !server_auth(&cert)?
            || is_disallowed(disallowed.as_ref(), &cert)?
        {
            continue;
        }
        bundle.extend(pem(&cert)?);
    }
    if bundle.is_empty() {
        return Err(io::Error::other(
            "Windows ROOT has no trusted server authentication certificates",
        ));
    }
    Ok(bundle)
}

fn server_auth(cert: &Certificate) -> io::Result<bool> {
    let mut size = 0;
    if unsafe { CertGetEnhancedKeyUsage(cert.0, 0, null_mut(), &mut size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut storage = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
    let usage = storage.as_mut_ptr().cast::<CTL_USAGE>();
    if unsafe { CertGetEnhancedKeyUsage(cert.0, 0, usage, &mut size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let usage = unsafe { &*usage };
    if usage.cUsageIdentifier == 0 {
        // Crypt32 distinguishes unrestricted use from an explicitly empty set.
        return Ok(io::Error::last_os_error().raw_os_error() == Some(CRYPT_E_NOT_FOUND));
    }
    let oids = unsafe {
        std::slice::from_raw_parts(usage.rgpszUsageIdentifier, usage.cUsageIdentifier as usize)
    };
    Ok(oids
        .iter()
        .any(|oid| unsafe { CStr::from_ptr((*oid).cast()) }.to_bytes() == b"1.3.6.1.5.5.7.3.1"))
}

fn is_disallowed(store: Option<&Store>, cert: &Certificate) -> io::Result<bool> {
    let Some(store) = store else {
        return Ok(false);
    };
    let found = Certificate(unsafe {
        CertFindCertificateInStore(
            store.0,
            X509_ASN_ENCODING,
            0,
            CERT_FIND_EXISTING,
            cert.0.cast(),
            null_mut(),
        )
    });
    if !found.0.is_null() {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(CRYPT_E_NOT_FOUND) {
        Ok(false)
    } else {
        Err(error)
    }
}

fn pem(cert: &Certificate) -> io::Result<Vec<u8>> {
    let cert = unsafe { &*cert.0 };
    let encode = |output, size| unsafe {
        CryptBinaryToStringA(
            cert.pbCertEncoded,
            cert.cbCertEncoded,
            CRYPT_STRING_BASE64HEADER,
            output,
            size,
        )
    };
    let mut size = 0;
    if encode(null_mut(), &mut size) == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut pem = vec![0; size as usize];
    if encode(pem.as_mut_ptr(), &mut size) == 0 {
        return Err(io::Error::last_os_error());
    }
    pem.truncate(size as usize);
    if pem.last() == Some(&0) {
        pem.pop();
    }
    Ok(pem)
}
