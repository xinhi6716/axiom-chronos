use serde_json::{json, Value};

pub fn platform_info() -> (String, String, String) {
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "local-host".into());
    let os = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let cpu = std::env::var("PROCESSOR_IDENTIFIER")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| std::env::consts::ARCH.into());
    (host, os, cpu)
}

#[cfg(windows)]
fn sample_windows_cpu_times() -> Result<(u64, u64, u64, u64, u64, u64, f64), String> {
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetSystemTimes;

    fn read_times() -> Result<(u64, u64, u64), String> {
        let mut idle = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut kernel = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut user = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let pack = |ft: FILETIME| ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
        Ok((pack(idle), pack(kernel), pack(user)))
    }

    let start = Instant::now();
    let (idle, kernel, user) = read_times()?;
    std::thread::sleep(Duration::from_millis(100));
    let (end_idle, end_kernel, end_user) = read_times()?;
    Ok((
        idle,
        kernel,
        user,
        end_idle,
        end_kernel,
        end_user,
        start.elapsed().as_secs_f64(),
    ))
}

#[cfg(not(windows))]
fn sample_windows_cpu_times() -> Result<(u64, u64, u64, u64, u64, u64, f64), String> {
    Err("not windows".into())
}

#[cfg(unix)]
fn unix_load_1m() -> Option<f64> {
    let mut avg = [0.0f64; 1];
    let rc = unsafe { libc::getloadavg(avg.as_mut_ptr(), 1) };
    if rc == 1 && avg[0].is_finite() {
        Some(avg[0])
    } else {
        None
    }
}

#[cfg(not(unix))]
fn unix_load_1m() -> Option<f64> {
    None
}

pub fn host_record_with<F>(is_windows: bool, cores: Option<usize>, mut sample: F) -> Value
where
    F: FnMut() -> Result<(u64, u64, u64, u64, u64, u64, f64), String>,
{
    if is_windows {
        let mut record = serde_json::Map::new();
        record.insert("cpu_busy_cores".into(), Value::Null);
        record.insert("cores".into(), cores.map(Value::from).unwrap_or(Value::Null));
        let Some(c) = cores.filter(|&n| n > 0) else {
            return Value::Object(record);
        };
        if c > 64 {
            record.insert(
                "cpu_load_unavailable".into(),
                Value::String("multiple Windows processor groups".into()),
            );
            return Value::Object(record);
        }
        if let Ok((idle, kernel, user, end_idle, end_kernel, end_user, elapsed)) = sample() {
            let kernel_delta = end_kernel.checked_sub(kernel);
            let user_delta = end_user.checked_sub(user);
            let idle_delta = end_idle.checked_sub(idle);
            if let (Some(kd), Some(ud), Some(id)) = (kernel_delta, user_delta, idle_delta) {
                if let Some(total) = kd.checked_add(ud) {
                    if total > 0 && id <= total && elapsed.is_finite() && elapsed > 0.0 {
                        let busy = (total - id) as f64 / total as f64 * c as f64;
                        if busy.is_finite() {
                            record.insert("cpu_busy_cores".into(), json!(busy));
                            record.insert("cpu_sample_seconds".into(), json!(elapsed));
                        }
                    }
                }
            }
        }
        Value::Object(record)
    } else {
        let load = unix_load_1m();
        json!({
            "load_1m": load,
            "cores": cores,
        })
    }
}

pub fn host_record() -> Value {
    let cores = std::thread::available_parallelism().ok().map(|n| n.get());
    host_record_with(cfg!(windows), cores, sample_windows_cpu_times)
}
