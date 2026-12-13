"""Combine the iPhone host and Bern watch IPA for re-signing by WatchBridge."""

import argparse
import copy
import hashlib
from pathlib import Path
import plistlib
import struct
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile


HOST = "Payload/Enji.app/"
WATCH = HOST + "Watch/Enji.app/"
WATCH_INFO = WATCH + "Info.plist"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def verify_archive(archive):
    names = archive.namelist()
    require(len(names) == len(set(names)), "Duplicate paths in IPA")
    require(archive.testzip() is None, "IPA checksum error")


def read_app(archive, root, platform):
    info = plistlib.loads(archive.read(root + "Info.plist"))
    executable = root + info["CFBundleExecutable"]
    require((archive.getinfo(executable).external_attr >> 16) & 0o111,
            f"Missing executable permissions on {executable}")
    binary = archive.read(executable)
    magic, cpu, _, kind, count = struct.unpack_from("<5I", binary)
    require((magic, cpu, kind) == (0xFEEDFACF, 0x0100000C, 2),
            f"Expected an arm64 Mach-O executable at {executable}")
    offset = 32
    platforms = []
    for _ in range(count):
        command, size = struct.unpack_from("<II", binary, offset)
        require(size >= 8 and offset + size <= len(binary), "Invalid Mach-O load command")
        if command == 0x32:  # LC_BUILD_VERSION
            platforms.append(struct.unpack_from("<I", binary, offset + 8)[0])
        offset += size
    require(platforms == [platform], f"Wrong platform for {executable}")
    return info


def verify_companion(host, watch):
    require(not host.get("ITSWatchOnlyContainer"), "Expected the real iPhone host")
    require("WKWatchOnly" not in watch, "WatchOnlyAppOnCompanion: remove WKWatchOnly")
    require(watch.get("WKRunsIndependentlyOfCompanionApp") is True,
            "Enji must run without the iPhone")
    require(watch.get("WKApplication") is True and watch["UIDeviceFamily"] == [4],
            "Missing watch app declaration")
    require("audio" in watch.get("UIBackgroundModes", []), "Missing watch background audio")
    bundle = host["CFBundleIdentifier"]
    require(watch.get("WKCompanionAppBundleIdentifier") == bundle
            and watch["CFBundleIdentifier"].startswith(bundle + "."),
            "Watch and iPhone bundle IDs do not match")
    for key in ("CFBundleShortVersionString", "CFBundleVersion"):
        require(host[key] == watch[key], f"Different {key} values")


def merge(phone, wrist, out):
    require(out.resolve() not in (phone.resolve(), wrist.resolve()), "Choose a separate output IPA")
    with ZipFile(phone) as ios, ZipFile(wrist) as watchos:
        verify_archive(ios)
        verify_archive(watchos)
        host = read_app(ios, HOST, 2)
        watch = read_app(watchos, WATCH, 4)
        require(not any(n.startswith(HOST + "Watch/") for n in ios.namelist()),
                "Use the original iPhone IPA, without an embedded watch")

        # Bern's watch-only container is replaced with a real iPhone app.
        # Only the embedded copy changes. The standalone input retains its flags.
        watch.pop("WKWatchOnly", None)
        watch["WKRunsIndependentlyOfCompanionApp"] = True
        verify_companion(host, watch)
        expected = {}
        with tempfile.TemporaryDirectory(dir=out.parent) as staging:
            tmp = Path(staging) / "combined.ipa"
            with ZipFile(tmp, "w") as dest:
                for archive, prefix in ((ios, "Payload/"), (watchos, HOST + "Watch/")):
                    for entry in archive.infolist():
                        name = entry.filename
                        if not name.startswith(prefix):
                            continue
                        data = plistlib.dumps(watch) if name == WATCH_INFO else archive.read(entry)
                        expected[name] = hashlib.sha256(data).digest()
                        dest.writestr(copy.copy(entry), data, compress_type=ZIP_DEFLATED, compresslevel=9)
            with ZipFile(tmp) as result:
                verify_archive(result)
                verify_companion(read_app(result, HOST, 2), read_app(result, WATCH, 4))
                require(set(result.namelist()) == expected.keys(), "Unexpected output files")
                for name, digest in expected.items():
                    require(hashlib.sha256(result.read(name)).digest() == digest,
                            f"Contents changed while packaging {name}")
            tmp.replace(out)
    print(f"{out.resolve()}  {out.stat().st_size} bytes  {hashlib.sha256(out.read_bytes()).hexdigest()}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("iphone_ipa", "watch_ipa", "output_ipa"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    merge(args.iphone_ipa, args.watch_ipa, args.output_ipa)
