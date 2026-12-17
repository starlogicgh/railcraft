# Releases: installers for macOS and Windows

Each app gets its own installer per platform:

| | macOS | Windows |
|---|---|---|
| Designer | `RailCraft_<version>_universal.dmg` | `RailCraft_<version>_x64-setup.exe` |
| Train library | `RailCraft Trains_<version>_universal.dmg` | `RailCraft Trains_<version>_x64-setup.exe` |

The Mac disk images run on Apple Silicon and Intel Macs (macOS 11 or later).
The Windows setup installs for the current user (no administrator needed),
adds a Start menu entry and an uninstaller.

## Making a release

1. Set the new `version` in the root `Cargo.toml` (`[workspace.package]`),
   commit and push it to `railcraft-master`.
2. Tag that commit and push the tag:
   ```bash
   git tag v0.1.0
   git push origin v0.1.0
   ```
3. GitHub Actions (`.github/workflows/release.yml`) builds the four installers
   and puts them in a **draft** release. Check it on GitHub, then publish it.

The tag has to match the version in `Cargo.toml`, or the workflow stops.
To try the installers without a release, run the workflow by hand
(Actions > Release > Run workflow); they are kept as build artifacts.

## Building one locally

```bash
cargo install cargo-packager --locked
cargo packager --release --formats dmg     # on a Mac: both disk images
cargo packager --release --formats nsis    # on Windows: both setups
cargo packager --release --packages railcraft --formats app   # just one app
```

The installers land in `target/release/`. The settings are under
`[package.metadata.packager]` in `crates/app/Cargo.toml` and
`crates/trains-app/Cargo.toml`.

## Icons

The icons are drawn in `packaging/icons/*.svg`. After changing one, run
`packaging/icons/make-icons.py` (on a Mac) to make the `.png` (window icon),
`.icns` (macOS) and `.ico` (Windows, also built into the `.exe`).

## Not signed yet

The installers are not signed by an identified developer, so the first start
needs one extra step:

- **macOS:** open the app; macOS says it can't check it. Open System Settings >
  Privacy & Security, scroll down and click **Open Anyway** next to the app's
  name. (The Mac apps are ad-hoc signed, so macOS doesn't call them damaged.)
- **Windows:** SmartScreen says it protected your PC: click **More info**, then
  **Run anyway**.

Signing later: an Apple Developer account ($99 a year) for signing and
notarizing on macOS (`signing-identity` plus the `APPLE_*` secrets), and a code
signing certificate, for example Azure Trusted Signing, on Windows.
