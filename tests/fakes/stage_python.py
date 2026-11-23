from pathlib import Path
import shutil
import sys
import zipfile


install = Path(sys.base_prefix)
target = Path(sys.argv[1])
target.mkdir()
shutil.copyfile(sys.executable, target / "python.exe")
for dll in install.glob("*.dll"):
    shutil.copyfile(dll, target / dll.name)

dlls = target / "DLLs"
dlls.mkdir()
for module in (install / "DLLs").glob("*"):
    if module.suffix in {".dll", ".pyd"} and not module.name.startswith("_test"):
        shutil.copyfile(module, dlls / module.name)

version = f"python{sys.version_info.major}{sys.version_info.minor}"
archive = install / f"{version}.zip"
if archive.is_file():
    shutil.copyfile(archive, target / archive.name)
else:
    library = install / "Lib"
    excluded = {"__pycache__", "site-packages", "test", "tests", "tkinter", "idlelib"}
    with zipfile.ZipFile(target / archive.name, "w") as package:
        for source in library.rglob("*.py"):
            relative = source.relative_to(library)
            if excluded.isdisjoint(relative.parts):
                package.write(source, relative.as_posix())

(target / f"{version}._pth").write_text(f"{version}.zip\nDLLs\n", encoding="ascii")
