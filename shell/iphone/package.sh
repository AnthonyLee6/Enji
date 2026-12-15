#!/bin/bash
set -euo pipefail
version=$(awk -F'"' '/^version = / {print $2; exit}' Bern.toml)
bundle=$(awk -F'"' '/^bundle_id = / {print $2; exit}' Bern.toml)
app="$PWD/Payload/Enji.app"
mkdir -p "$app"
xcrun --sdk iphoneos swiftc -parse-as-library -target arm64-apple-ios16.0 -sdk "$(xcrun --sdk iphoneos --show-sdk-path)" -Osize -Xlinker -dead_strip shell/iphone/Host.swift -o "$app/Enji"
xcrun strip -x "$app/Enji"
xcrun actool assets/icon/Enji.icon --compile "$app" --platform iphoneos --target-device iphone --minimum-deployment-target 16.0 --app-icon Enji --output-partial-info-plist "$PWD/icons.plist"
python3 - "$bundle" "$version" "$app" <<'PY'
from pathlib import Path
import plistlib, sys
bundle, version, app = sys.argv[1:]
info = plistlib.loads(Path('icons.plist').read_bytes())
info.update(CFBundleIdentifier=bundle, CFBundleName='Enji Music', CFBundleDisplayName='Enji Music',
            CFBundleExecutable='Enji', CFBundlePackageType='APPL', CFBundleInfoDictionaryVersion='6.0',
            CFBundleDevelopmentRegion='zh-Hans', CFBundleLocalizations=['zh-Hans','en'],
            CFBundleShortVersionString=version, CFBundleVersion=version, MinimumOSVersion='16.0',
            CFBundleSupportedPlatforms=['iPhoneOS'], UIDeviceFamily=[1], LSRequiresIPhoneOS=True,
            NSCalendarsFullAccessUsageDescription="按手表发来的时间添加 Enji 续签提醒，提前续签时更新原提醒以避免重复。",
            NSCalendarsUsageDescription="添加并更新 Enji 手表续签提醒。",
            UILaunchScreen={}, UISupportedInterfaceOrientations=['UIInterfaceOrientationPortrait'])
Path(app, 'Info.plist').write_bytes(plistlib.dumps(info))
PY
zip -q -9 -r "Enji-$version-ios.ipa" Payload
