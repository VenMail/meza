# Release signing — Mezaam

This runbook documents how the Android APK and Windows EXE get signed,
where the credentials live, and how to rotate them.

## Android — release keystore

**File:** `app/android/keystores/mezaam-release.jks`
(gitignored — do NOT commit)

**Backup:** copy `mezaam-release.jks` + `key.properties` to a password
manager or an encrypted archive you trust. Losing the keystore means
you can never update the app on Play Store without a full re-install —
Google has no way to reset it.

### Credentials (current)

| Field            | Value                    |
|------------------|--------------------------|
| Keystore file    | `mezaam-release.jks`     |
| Key alias        | `mezaam`                 |
| Store password   | `mezaam-release-2026`    |
| Key password     | `mezaam-release-2026`    |
| Certificate DN   | `CN=Mezaam, OU=Apps, O=Brainpad, L=Lagos, ST=Lagos, C=NG` |
| Validity         | 10,000 days (~27 years)  |
| Algorithm        | RSA 2048 / SHA256withRSA |

These are the *current dev-field* passwords. **Rotate before the first
Play Store upload** (see "Rotation" below) and replace with high-entropy
values kept in a password manager.

### How it's wired

- `app/android/key.properties` — the Gradle loader reads this file at
  build time. It's gitignored.
- `app/android/app/build.gradle.kts` — loads the properties, creates a
  `release` signing config, uses it for `buildTypes.release`. Falls
  back to debug signing if the keystore or `key.properties` is missing,
  so `flutter run --release` still works on a fresh clone without the
  signing material.

### Regenerating from scratch

```bash
cd app
keytool -genkey -v \
    -keystore android/keystores/mezaam-release.jks \
    -keyalg RSA -keysize 2048 \
    -validity 10000 \
    -alias mezaam \
    -storepass <STORE_PW> -keypass <KEY_PW> \
    -dname "CN=Mezaam, OU=Apps, O=Brainpad, L=Lagos, ST=Lagos, C=NG"
```

Then update `android/key.properties` with the new passwords.

### Rotation

If a keystore is compromised:

1. Generate a new keystore (above).
2. Update `key.properties`.
3. Upload to Play Console → **Release → Setup → App signing** → **Request
   upload key reset**. Google takes 48h to approve. Existing installs
   will still update via Google's own app-signing key.

## Windows — code signing (deferred)

The Windows bundle (`mezaam-windows.zip`) is **not Authenticode-signed**
yet. Users will see a Microsoft SmartScreen "Unrecognized app" warning
on first run; clicking "More info → Run anyway" installs the app
normally. This is expected for an indie release until we obtain a
signing certificate.

### Getting a code-signing cert

Vendors that issue EV or OV Authenticode certs (cheapest first):
- **SSL.com** EV code signing — ~USD 349/yr
- **Sectigo** Standard OV — ~USD 229/yr
- **DigiCert** EV — ~USD 699/yr

EV certs bypass SmartScreen immediately; OV certs build reputation over
the first few hundred installs and then stop warning.

### Signing once we have a cert

```powershell
# Assuming cert installed in Current User → Personal
signtool sign /n "Brainpad" /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 `
    build\windows\x64\runner\Release\mezaam.exe
```

Re-zip `Release\` as `mezaam-windows.zip`. The sig embeds inside the
EXE, not the zip — zipping after signing is safe.

## Build commands (reference)

```bash
# Android release APK (from app/)
flutter build apk --release
# → build/app/outputs/flutter-apk/app-release.apk

# Windows release bundle (from app/)
flutter build windows --release
# → build/windows/x64/runner/Release/
# NOTE: the cmake_install step currently fails on VS 2019 BuildTools
# (shipped cmake is 3.20; some plugins now want 3.23+). All build
# artifacts are still produced; we assemble the distribution
# manually. See `scripts/package-windows.ps1` (TODO) or:
#     cp app/windows/flutter/ephemeral/flutter_windows.dll <Release>
#     cp app/windows/flutter/ephemeral/icudtl.dat          <Release>
#     cp build/windows/x64/plugins/*/Release/*.dll         <Release>
#     cp build/windows/x64/_deps/sentry-native-build/Release/sentry.dll <Release>
#     mkdir <Release>/data
#     cp -r build/flutter_assets                           <Release>/data/

# Package both for the landing page
cp build/app/outputs/flutter-apk/app-release.apk site/download/mezaam-android.apk
powershell -Command "Compress-Archive -Path 'build/windows/x64/runner/Release/*' -DestinationPath 'site/download/mezaam-windows.zip' -Force"
```
