<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Recipes: Build and run visual file workflows"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Recipes</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/Recipes/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/Recipes/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/Recipes/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/Recipes/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#get-started">Get started</a> &middot; <a href="#keyboard">Shortcuts</a> &middot; <a href="#save-share-and-privacy">Privacy</a> &middot; <a href="#build-on-windows">Build</a> &middot; <a href="https://github.com/rusty-win-tools/Recipes/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

Build a sequence of file operations, inspect what will change, then create a **new set of copies**. Recipes runs locally on Windows 10 or 11, on x64 and ARM64. It needs neither scripts nor an account.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/Recipes/releases/latest/download/Recipes-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/Recipes/releases/latest/download/Recipes-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/Recipes/releases/latest/download/Recipes-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/Recipes/releases/latest/download/Recipes-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Recipes** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `Recipes.exe`. Keep `rusty-recipes-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`Recipes.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\Recipes-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/Recipes/releases/latest/download/SHA256SUMS.txt) from the same release.

## Get started

1. Start in **Builder**, or open **Library** for the photo, invoice and monthly archive templates. Choose **New recipe** for a blank workflow. Select a numbered step to edit it, add steps from **+ Add step**, and drag the handles or use **Up** and **Down**. The builder flags invalid combinations before preview.
2. Drop multiple files or folders anywhere, or use **Files**. A folder adds its direct files in name order, not subfolders. Reorder the list to change sequence numbers. Command-line arguments are also treated as input paths only.
3. **Preview** is a dry run. It performs image processing and text extraction in memory without writing results. On **Review**, inspect before/after photos, sizes, names, subfolders, text and proposed spreadsheet rows. Exclude unwanted files and correct invoice fields. Changing the recipe or inputs requires a new preview.
4. Choose a parent folder and confirm **Create copies**. Each run creates `Recipes - <recipe name>`, adding `(2)`, `(3)` and so on when needed. Names within the batch are also disambiguated. Existing files are never replaced. If a source has changed since preview, Recipes skips it and explains why.
5. **Results** lists saved, excluded, failed and cancelled files. Inspect a file in Explorer, use successful copies as the next inputs, or retry failures in a fresh preview. Cancel with **Esc**; an active codec or OCR call may finish first. Completed files remain. If an aggregate fails or is interrupted, check the error and free space, then return to **Review** to create a fresh set.

## Two useful workflows

**Photos for Relay** fits each photo inside 1,920 × 1,920 pixels without upscaling, converts it to lossless WebP and creates `Photos.zip` with DEFLATE compression. Choose the ZIP in Results, **Rusty Relay → Review handoff → Open and queue**, then choose the receiving PC and approve the transfer in Relay. No transfer starts from a recipe.

**Monthly invoices** reads local text or uses Windows OCR on scans and PDF pages. Each input is one invoice. Choose month-first or day-first for ambiguous dates. Check vendor, invoice number, date and total in Review; parsing is heuristic, primarily for English labels. The template names each copy `{date} - {vendor} - {number}`, groups it by `YYYY-MM`, adds the raw recognized text beside it as `.text.txt`, and writes `Invoices.csv`. Corrections affect naming, grouping and the register, not the original or the raw text. Missing values use `Undated`, `Unknown` or the original stem in names. Enter dates as `YYYY-MM-DD` or leave blank.

## Steps and limits

- Use 1–16 steps. File operations precede **Export spreadsheet**, **Compress** and **Open with Rusty**, in that order when present. **Adjust image** can repeat to combine rotations, mirroring or grayscale. **Convert image** chooses the final encoding, performed once after edits. Put **Extract text** before resizing for best OCR quality, and before steps that need its fields.
- **Rename** takes literal text and `{stem}`, `{index}` (001-based input position), `{modified}` (UTC date), `{date}`, `{month}`, `{number}` and `{vendor}`. Extensions are assigned automatically. Unsafe Windows characters and device names are cleaned; stems are limited to 140 UTF-16 units. **Organize** groups by invoice month, modification month (UTC) or output extension.
- Choose up to 256 local files, 128 MiB each and 2 GiB of inputs per batch. Network paths, junctions, symlinks and online-only items are not supported. Use a local folder with space for all copies, text, the optional ZIP and staging. Output is file content, not a backup of permissions, timestamps or alternate streams.
- Still JPEG, PNG, BMP and WebP images are supported up to 32 megapixels, 16,384 pixels per side and 160 MiB decoded. Resize edges are 1–8,192 pixels. Image edits apply orientation, use 8-bit color and do not retain embedded metadata. JPEG uses a white matte. Animated files are not supported for image operations.
- **Extract text** reads UTF-8 or BOM-marked UTF-16 TXT, CSV, MD and LOG files. Photos and unlocked PDFs (1–24 pages) require an installed Windows OCR language matching your profile. PDF pages are rendered and recognized, not read from a text layer. Extracted UTF-8 text is limited to 128 KiB per input. Low-contrast scans, complex layouts and unusual date formats can produce mistakes. DOCX, XLSX, PPTX and ZIP are also accepted for file-only steps, not text extraction.
- **Export spreadsheet** produces comma-delimited, UTF-8 BOM CSV for successful copies, with optional 240-character text excerpts. Formula-like cells are prefixed with an apostrophe. Import as UTF-8 text to preserve leading zeros. **Compress** creates a separate, unencrypted ZIP of successful copies, their text and any saved CSV. Already compressed images may not shrink.

## Save, share and privacy

**Save** updates the open library recipe; **More → Save a copy** creates another. Library holds up to 128 recipes. **Export JSON** writes the current recipe to a new file; **Import JSON** opens a validated version-1 recipe (up to 64 KiB) for inspection. Save it to keep a library copy. Recipe files carry only the name, version, steps and settings: no input/output paths, executable paths, commands or automatic launches. Unknown actions and fields are rejected.

Recipes has no network service, telemetry, automatic uploads or remote OCR. The local library and appearance settings live in `%LOCALAPPDATA%\Rusty\Recipes.WinUI`. Queue entries, previews, corrections and the last ten run reports are session-only. Output files remain where you saved them. Names, sidecars, CSV and ZIP files may contain sensitive data. Only copy or share them deliberately.

Optional handoff targets are **Rusty Relay**, **Rusty Image Converter** and **Rusty File Compressor**. Recipes looks for the MSI installation under `%LOCALAPPDATA%\Rusty Apps`, then WinUI Hub's copy under `%LOCALAPPDATA%\Rusty\Hub.WinUI\Rusty\apps`, then the classic Hub copy, then a trusted executable beside `Recipes.exe` or in an adjacent app folder. Verify the displayed executable and file list before confirming. Close any running instance first.

Image Converter and File Compressor need a release supporting `--handoff` (1.1 or newer) and accept up to 64 results at a time. Relay takes file paths directly. Opening another app only queues files; networking and transfer approvals are handled in Relay. If an app is unavailable or outdated, drag files from the results folder instead.

## Keyboard

| Shortcut | Action |
| --- | --- |
| `Ctrl+1` through `Ctrl+5` | Builder, Files, Review, Results, Library |
| `Ctrl+N` / `Ctrl+S` / `Ctrl+Shift+S` | New, save, save a copy |
| `Ctrl+I` / `Ctrl+E` | Import / export recipe JSON |
| `Ctrl+O` / `Ctrl+Shift+O` | Add files / folders |
| `Ctrl+D` / `Ctrl+Enter` | Choose destination / preview only |
| `Ctrl+Up` / `Ctrl+Down` | Move the selected step outside a text field |
| `Ctrl+F` / `Ctrl+B` | Filter Files or Library / toggle sidebar |
| `Esc` | Cancel current work or dismiss a dialog |

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

To reuse inputs, drop them into the app first. **Attach last drop** adds up to
64 local paths to a draft. Saving records the paths in plain text, not the files
or unsaved changes. Review the list and use **Open inputs in this view** to send
it through the normal drop handler. Existing format and item limits still apply.
Removing a workset never removes source files.

Worksets remember pages and optional inputs, not recipe edits. Use **Save** in Builder to keep your recipe.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\Recipes.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyRecipes.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `Recipes.exe` in the build output. Keep `rusty-recipes-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build on Windows

Use current stable Rust with the MSVC toolchain, Visual Studio C++ Build Tools, the Windows SDK (including `rc.exe`) and PowerShell. Install the Rust target and corresponding MSVC libraries for your chosen architecture. The release script checks formatting, tests and Clippy, builds the Rust engine with the static CRT and creates the portable ZIP under `dist`.

```powershell
cargo fmt --all --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
.\release.ps1
# Or select a target explicitly:
.\release.ps1 -Architecture arm64
```

Cross-target tests are compiled but must be run on the matching architecture. Tests generate isolated synthetic inputs; they do not launch desktop tools or send files.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
