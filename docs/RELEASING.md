# Releasing AirMedia Player

## In-app updater signing (one-time setup)

The in-app updater downloads a release asset, checks its SHA-256 against `SHA256SUMS.txt`,
and accepts that file only if `SHA256SUMS.txt.minisig` verifies against a public key compiled
into the app (`src/update/verify.rs`, `PUBLIC_KEYS`). An unsigned or mismatched release is
never installed.

1. Install minisign (`winget install jedisct1.minisign`, `brew install minisign`, or `apt install minisign`).
2. Generate an unencrypted key pair (the GitHub secret store protects it):
   ```
   minisign -G -E -W -p airmedia.pub -s airmedia.key
   ```
   `-E` is required with minisign 2.x: its default SLH-DSA keys ("minisign2") are not understood
   by CI's minisign 0.12 or by the app's verifier. The `.pub` comment must read
   `minisign public key`, not `minisign2 public key`.
3. In GitHub → Settings → Secrets and variables → Actions, add `MINISIGN_SECRET_KEY` with the
   full contents of `airmedia.key`.
4. Copy the second line of `airmedia.pub` (starts with `RW`) into `PUBLIC_KEYS` in
   `src/update/verify.rs` and commit.
5. Keep `airmedia.key` in an offline backup. Never commit it.

### Rotating the key
Add the new public key to `PUBLIC_KEYS` (keep the old one), ship a release signed with the
**old** key, then switch the secret to the new key. Remove the old public key one release later.

## Cutting a release
1. Bump the version: `bump_version.ps1 <x.y.z>` and commit.
2. Run the **Release** workflow (Actions → Release → Run workflow). Leave *pre-release* unchecked
   for builds the updater should offer: it only follows `releases/latest`.
3. The release job fails if `MINISIGN_SECRET_KEY` is missing.

## Assets the updater expects
| Platform | Asset |
|---|---|
| Windows installer | `airmedia-v{V}-windows-x64-setup.exe` (run with `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /RELAUNCH`) |
| Windows portable | `airmedia-v{V}-windows-x64.zip` |
| macOS | `airmedia-v{V}-macos-universal.dmg` |
| Linux | `airmedia-v{V}-linux-x86_64.tar.gz` |
| Android | `airmedia-v{V}-android-universal.apk` (opened in browser) |

Renaming any of these breaks updates for that platform.
