import io
import plistlib
import sys
from pathlib import Path, PurePosixPath
from zipfile import ZipFile


def extract_from(package, root):
    entries = package.namelist()
    for name in entries:
        if not name.lower().endswith(".xcframework/info.plist"):
            continue
        metadata = plistlib.loads(package.read(name))
        for library in metadata["AvailableLibraries"]:
            if (library["SupportedPlatform"] != "ios"
                    or library.get("SupportedPlatformVariant")
                    or "arm64" not in library["SupportedArchitectures"]):
                continue
            path = (PurePosixPath(name).parent / library["LibraryIdentifier"]
                    / library["LibraryPath"])
            if path.suffix == ".framework":
                path /= path.stem
            if str(path) in entries:
                destination = root / "onnxruntime-device"
                destination.write_bytes(package.read(str(path)))
                return destination

    for name in entries:
        path = PurePosixPath(name)
        if not (path.suffix.lower() in {".zip", ".xcframework"}
                and ("ios" in name.lower() or "xcframework" in name.lower())):
            continue
        with ZipFile(io.BytesIO(package.read(name))) as nested:
            result = extract_from(nested, root)
            if result:
                return result

    for name in entries:
        path = PurePosixPath(name)
        if ("ios-arm64" in path.parts and path.name == "libonnxruntime.a"):
            destination = root / "onnxruntime-device"
            destination.write_bytes(package.read(name))
            return destination
    return None


root = Path(sys.argv[1])
with ZipFile(root / "onnxruntime.nupkg") as package:
    library = extract_from(package, root)
    if library is None:
        for name in package.namelist():
            if "ios" in name.lower() or "xcframework" in name.lower():
                print(name, file=sys.stderr)
        raise SystemExit("Microsoft.ML.OnnxRuntime package lacks an iOS device library")
    print(library)
