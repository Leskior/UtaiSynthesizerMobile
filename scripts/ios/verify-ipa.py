import plistlib
import struct
import sys
from zipfile import ZipFile

with ZipFile(sys.argv[1]) as ipa:
    plist_paths = [p for p in ipa.namelist() if p.startswith('Payload/')
                   and p.count('/') == 2 and p.endswith('.app/Info.plist')]
    if len(plist_paths) != 1:
        raise SystemExit('IPA must contain one top-level app')
    plist_path = plist_paths[0]
    info = plistlib.loads(ipa.read(plist_path))
    if info.get('CFBundleIdentifier') != 'com.utaisynthesizer.app':
        raise SystemExit(f'Unexpected bundle identifier: {info.get("CFBundleIdentifier")}')
    binary_path = plist_path.rsplit('/', 1)[0] + '/' + info['CFBundleExecutable']
    with ipa.open(binary_path) as binary:
        header = binary.read(8)
    if len(header) != 8 or struct.unpack('<II', header) != (0xFEEDFACF, 0x0100000C):
        raise SystemExit('App executable must be an ARM64 Mach-O')
    print(f"Verified ARM64 IPA: {info['CFBundleIdentifier']} {info['CFBundleShortVersionString']}")
