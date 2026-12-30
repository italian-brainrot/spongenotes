# SpongeNotes

SpongeNotes is a local, encrypted Markdown notebook written in Rust. The storage
API and the native desktop UI are in the same crate, but the API does not depend
on a windowing system.

## Run

Rust 1.99 or newer is required.

```sh
cargo run -- --folder /path/to/notebook
```

The folder can also be set with `SPONGENOTES_FOLDER`. If neither is provided,
SpongeNotes uses `$HOME/spongenotes`. On first run, enter a password twice to
create the vault. On later runs, enter it once to unlock. The password is not
stored and there is no recovery mechanism.

Other startup options:

```text
--folder PATH   notebook folder
--note NAME     open a note after unlocking
--journal       open the journal after unlocking (the default)
```

### Controls

- **Journal** opens today's automatically-created daily note and previous
  non-empty daily notes.
- Click rendered text to edit it. Drag to select text without leaving view mode.
- **Edit / View** switches between syntax-highlighted Markdown source and the
  rendered document. **Save** or Ctrl/Cmd+S saves immediately; edits also
  autosave after a short pause.
- `[[note name]]`, `[[note name|label]]`, `#note_name`, and `[label](note:note
  name)` open internal notes. Missing targets are created automatically.
- Code blocks have syntax highlighting and a **Copy** button.
- Inline `$...$` and display `$$...$$` math is rendered with a pure-Rust LaTeX
  renderer. Raw HTML is displayed as source, never executed.
- Paste an image while editing to save it in `assets/`; dropped image and
  attachment files work the same way. Image links open with the desktop's
  default application. Drag the dot at an image's lower-right corner to resize
  it; the width is saved in `config/image-sizes.json`.
- **Lock** saves and drops the unlocked keys. The light/dark control persists
  the theme in the notebook's `config/settings.json`.

## Portable folder layout

```text
notebook/
├── assets/                 images and attachments
├── pages/                  encrypted Markdown notes
└── config/
    ├── vault.json          KDF parameters and password verifier
    ├── image-sizes.json    per-note image widths
    └── settings.json       UI settings
```

Note names are reversible path segments. `/`, `\`, `%`, and control characters
are percent-encoded in filenames, and names are validated before every access.
A note named `Ideas` is stored as `pages/Ideas.md.age`; its contents are binary
authenticated encryption, not plaintext Markdown with a different extension.

The vault derives two independent AES-256 keys with Argon2id. A known verifier
is encrypted to detect an incorrect password. Note files use a fresh random
96-bit nonce and AES-256-GCM, with the note name as associated data so encrypted
files cannot be swapped between names. Saves use an encrypted temporary file,
`sync_all`, and rename. Derived keys and UI password buffers are zeroized when
no longer needed.

Note bodies are encrypted. Images, attachments, filenames, and UI metadata are
local files and are not encrypted by this application; use disk encryption or
another protected portable folder if those also need protection. The version-1
format uses standard cryptographic primitives but has not been independently
audited.

## Rust API

The crate root exports `NoteStore`, `Note`, `NoteMetadata`, `Settings`, and
`validate_note_name`.

```rust
use spongenotes::{Note, NoteStore};

# fn example() -> spongenotes::Result<()> {
let store = NoteStore::create("./my-notebook", "a password")?;
store.create_note("Ideas")?;
store.update_note("Ideas", "# Ideas\n\nSome **Markdown**.")?;

let note = store.open_or_create_note("Ideas")?;
assert_eq!(note.name, "Ideas");

let renamed = store.rename_note("Ideas", "Project ideas")?;
assert_eq!(renamed.content, note.content);
# Ok(())
# }
```

Use `NoteStore::unlock` (or its `open` alias) for an existing folder. The store
also provides note listing/deletion, daily-note listing, asset saving/resolution,
image widths, and settings.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --all-features
cargo test --no-default-features   # storage and Markdown without GUI dependencies
```

The test suite covers encryption and tamper detection, wrong passwords, note
CRUD and renaming, safe filenames/assets, CommonMark/GFM/math parsing, internal
links, and headless rendering of Markdown, code, images, and LaTeX.

## Implementation notes

The UI uses `eframe`/`egui`; Markdown parsing uses `markdown-rs`; syntax
highlighting uses `syntect` with its pure-Rust regex backend; LaTeX uses
`latex-rust` with embedded fonts and native egui shapes. No JavaScript, webview,
or external TeX installation is required.

The current iteration intentionally keeps attachments as local files and opens
unsupported formats with the operating system. A future iteration can add
inline PDF and other note-specific viewers without changing the storage API.
