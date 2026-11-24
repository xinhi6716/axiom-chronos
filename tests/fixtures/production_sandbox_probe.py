import ctypes
from ctypes import wintypes
from pathlib import Path


def sandbox_probe(original, declared=None):
    api = ctypes.WinDLL('advapi32', use_last_error=True)
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel.GetCurrentProcess.restype = wintypes.HANDLE
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel.LocalFree.argtypes = [ctypes.c_void_p]
    api.OpenProcessToken.argtypes = [wintypes.HANDLE, wintypes.DWORD, ctypes.POINTER(wintypes.HANDLE)]
    api.GetTokenInformation.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p,
                                        wintypes.DWORD, ctypes.POINTER(wintypes.DWORD)]
    api.ConvertSidToStringSidW.argtypes = [ctypes.c_void_p, ctypes.POINTER(wintypes.LPWSTR)]

    class SidAndAttributes(ctypes.Structure):
        _fields_ = [('sid', ctypes.c_void_p), ('attributes', wintypes.DWORD)]

    class Groups(ctypes.Structure):
        _fields_ = [('count', wintypes.DWORD), ('first', SidAndAttributes)]

    def checked(result):
        if not result:
            raise ctypes.WinError(ctypes.get_last_error())

    token = wintypes.HANDLE()
    checked(api.OpenProcessToken(kernel.GetCurrentProcess(), 8, ctypes.byref(token)))
    capabilities = []
    try:
        size = wintypes.DWORD()
        app_container = wintypes.DWORD()
        checked(api.GetTokenInformation(token, 29, ctypes.byref(app_container),
                                        ctypes.sizeof(app_container), ctypes.byref(size)))
        api.GetTokenInformation(token, 30, None, 0, ctypes.byref(size))
        groups = ctypes.create_string_buffer(size.value)
        checked(api.GetTokenInformation(token, 30, groups, size, ctypes.byref(size)))
        if len(groups):
            count = wintypes.DWORD.from_buffer(groups).value
            for index in range(count):
                entry = SidAndAttributes.from_buffer(groups, Groups.first.offset
                                                     + index * ctypes.sizeof(SidAndAttributes))
                sid = wintypes.LPWSTR()
                checked(api.ConvertSidToStringSidW(entry.sid, ctypes.byref(sid)))
                capabilities.append(sid.value)
                kernel.LocalFree(ctypes.cast(sid, ctypes.c_void_p))
    finally:
        kernel.CloseHandle(token)

    cwd = Path.cwd()
    outside_read = outside_write = False
    try:
        Path(original, 'never-declared.txt').read_bytes()
        outside_read = True
    except (PermissionError, FileNotFoundError):
        pass
    try:
        with Path(original, 'never-declared.txt').open('ab'):
            outside_write = True
    except (PermissionError, FileNotFoundError):
        pass
    staged = None
    staged_write = False
    if declared and Path(declared).is_file():
        staged = Path(declared).read_text(encoding='utf-8').strip()
        try:
            with Path(declared).open('ab'):
                staged_write = True
        except PermissionError:
            pass
    return {'app_container': bool(app_container.value), 'capabilities': capabilities,
            'cwd': str(cwd), 'outside_read': outside_read, 'outside_write': outside_write,
            'repo_metadata': (cwd / '.git').exists(),
            'undeclared': (cwd / 'never-declared.txt').exists(), 'staged': staged,
            'staged_write': staged_write}
