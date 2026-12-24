# Ways to release Editelier

Checked on 24 December 2026 against Microsoft's, GitHub's and SignPath's own pages; each cost and rule links to its page. Prices change, so open the link again before paying for anything. Nothing here has been bought or signed up for.

**Where it stands:** five unsigned pre-releases are already on GitHub (v0.1.0 to v0.5.0, the last one on 1 December 2026). What's missing is a build that Windows trusts.

**Recommendation:** publish on the Microsoft Store (option A). It costs nothing, Microsoft signs the app, and people get no warning when they install it. Until then, keep offering the unsigned portable ZIP on GitHub (option B).

## The options

| Option | Cost | What people see | What it needs from Vin | Fits? |
|---|---|---|---|---|
| **A. Microsoft Store, MSIX** | Free: no registration fee ([account page][account]), and Microsoft signs MSIX packages ([signing options][signing]) | No warning ([signing options][signing]) | An individual developer account (photo ID and a selfie), the name check, pressing Submit | **Yes, recommended** |
| **B. GitHub Release, unsigned** | Free. Each file under 2 GiB, no limit on total size or downloads ([GitHub][gh-releases]) | "Windows protected your PC", then **Run anyway** ([SmartScreen][smartscreen]). Every new version starts again with no reputation | Pressing Publish | Yes, until A is live |
| **C. GitHub Release signed through SignPath Foundation** | Free for projects they accept ([terms][signpath]) | Signed, but still a warning until enough people have installed it | An application, two-step sign-in, approving each release by hand | Not yet, see below |
| **D. Azure Artifact Signing** | About US$9.99 a month ([signing options][signing]) | Signed, warning until reputation builds | Nothing: individuals can only join from the USA and Canada ([signing options][signing]) | **No**, not open to an individual in Singapore |
| **E. A certificate from a certificate company (OV)** | US$150 to 300 a year ([signing options][signing]) | Signed, warning until reputation builds | Buying it and renewing it every year | Not worth it while A is free |
| **F. The dearer certificate (EV)** | US$400 or more a year ([signing options][signing]) | The same as E: since 2024 it no longer skips the warning | Buying it | No |

Why not C yet: SignPath's [terms][signpath] ask for a known project with "a certain verifiable reputation", and say a project "may not contain any proprietary, non open-source component". Editelier's logo and studio art are all rights reserved (`NOTICE.md`), so ask SignPath about that before applying. A code signing policy also has to be on the project's home page.

Why not sell or sign with our own test certificate: Microsoft calls a self-signed certificate "unsuitable for public distribution" ([signing options][signing]). Earlier releases offered an MSIX signed that way, which asks people to trust our test certificate on their PC. **Leave it out of the next release** and offer the portable ZIP only.

## A. Microsoft Store

Vin's part, step by step, is in [NEEDS-VIN.md](NEEDS-VIN.md): the name check (3), the developer account (4) and reserving the name (5). Then:

1. Vin sends the three lines from **Product identity**. They go into `packaging/identity.store.json` with the keys of `packaging/identity.dev.json` (`name`, `publisher`, `publisherDisplayName`). They aren't secret, because they're in every installed copy.
2. On the PC, `cargo xtask package` builds the unsigned MSIX in `target/msix/`. Don't add `--dev-cert`: the Store signs it.
3. Run the checks under "Before any release".
4. In Partner Center, fill in the listing. The privacy policy needs a public address, so put `docs/PRIVACY.md` on the landing page first.
5. Vin presses **Submit**. Microsoft reviews it before it appears.

## B. Unsigned GitHub Release (what to do meanwhile)

On the Windows PC, in PowerShell, from the repository folder.

1. **Set the version** in `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` and `ui/package.json`, then merge that to `main`.
2. **Get the exact code:**
   ```powershell
   cd "C:\Coding Projects\editelier"
   git switch main
   git pull
   git status --short
   ```
   The last command must print nothing.
3. **Build FFmpeg** (only when `packaging/build-ffmpeg.sh` has changed, or `third_party\ffmpeg-lgpl` is missing):
   ```powershell
   wsl bash packaging/build-ffmpeg.sh
   ```
4. **Build the portable ZIP:**
   ```powershell
   cargo xtask package --portable
   ```
   It ends in `target\package\Editelier-<version>-portable-x64.zip`. If it warns about "the dev-only BtbN FFmpeg", stop and do step 3: that build must not be published.
5. **Run the checks** under "Before any release".
6. **Pack FFmpeg's source and the checksums.** The LGPL asks for the exact source beside the program (`docs/LEGAL-REVIEW.md` section 2).
   ```powershell
   Compress-Archive -Path third_party\ffmpeg-lgpl-src\* -DestinationPath target\package\ffmpeg-lgpl-source.zip -Force
   cd target\package
   Get-FileHash *.zip -Algorithm SHA256 | ForEach-Object { "$($_.Hash.ToLower())  $(Split-Path $_.Path -Leaf)" } | Set-Content SHA256SUMS.txt
   ```
   Delete any older `.zip` from `target\package` first, or it ends up in the list.
7. **Make a draft release:** on GitHub, **Releases**, **Draft a new release**, a new tag such as `v0.6.0` on `main`, tick **Set as a pre-release**, and attach the two ZIPs and `SHA256SUMS.txt`. Copy the notes of v0.5.0 and change what's new; leave its MSIX section out.
8. Download the ZIP from the draft, unzip it somewhere new, start `editelier.exe`, and export one short clip.
9. Vin presses **Publish release**.

Two free extras for later, both needing Vin's yes first:

- **Immutable releases:** once published, files and tag can't be swapped, by us or by anyone who got into the account ([GitHub][immutable]). GitHub's advice is the order above: draft, attach everything, then publish.
- **Building the ZIP on GitHub instead of the PC:** GitHub's Windows machines are free for public repositories ([GitHub][billing]), and a build there can carry an [attestation][attest], a signed note of which code and which run made the file. That needs a new workflow.

## Before any release

1. `cargo xtask check` and `cargo xtask layers` pass.
2. `cargo xtask accept A-LEGAL-01` (FFmpeg is our LGPL build), `A-LEGAL-04` (no automation channel in the release build) and `A-LEGAL-05` (no network calls) pass.
3. The boxes in [LEGAL-REVIEW.md](LEGAL-REVIEW.md) are ticked for this version.
4. A project saved by the version before opens, and looks the same.

[account]: https://learn.microsoft.com/en-us/windows/apps/publish/partner-center/open-a-developer-account?tabs=individual
[signing]: https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options
[smartscreen]: https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation
[signpath]: https://signpath.org/terms
[gh-releases]: https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases
[immutable]: https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases
[billing]: https://docs.github.com/en/billing/concepts/product-billing/github-actions
[attest]: https://docs.github.com/en/actions/concepts/security/artifact-attestations
