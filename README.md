# Patina

Patina is a small, private, native browser for macOS, written in Rust with Winit and Wry. It uses the
system's own web engine (WKWebView), so it stays small and gets security updates with the system. It
is also written for Windows (WebView2) and Linux (WebKitGTK, X11), where several macOS features fall
back to simpler versions or are missing.

## Run

```sh
cargo run --release              # start Patina
cargo install --path .           # install the `patina` command
./scripts/build-macos-app.sh     # build dist/Patina.app
```

Rust 1.89 or newer is needed.

The app bundle is needed for some things: choosing Patina as the default browser, and website access to
the camera, microphone or location. `PATINA_ARCH=arm64|x86_64` picks the architecture and
`PATINA_APP_OUTPUT` the destination. The script signs for local use only; giving the app to other
people needs a Developer ID and notarization.

## What it can do

**Tabs.** Groups with names and colours, pinned tabs, drag to reorder, vertical or horizontal tabs, mute,
duplicate, reopen closed tabs with their history, split view, and pop-out windows that keep the live
page. Right-click a tab or group for all options.

**Spaces.** Separate sets of tabs. A space can have *separate sign-ins*: its own cookies and site data, so
you can use two accounts of one site side by side. Deleting such a space deletes its data.

**Profiles.** For people, or for work and fun: each profile has its own tabs, history, bookmarks,
extensions, settings, theme, cookies and sign-ins, in its own window. With more than one, Patina asks at
the start who is using it. *Show on startup* turns that off, or on with a single profile. A profile's picture is an icon, letters,
an emoji or a photo, with any colour and one of three shapes; drag the cards to reorder them. Switch with the
picture in the toolbar, the menu or Settings > Profiles. *Guest mode* starts empty and leaves nothing behind.

**Sleeping tabs.** Tabs you have not used for 30 minutes free their memory and come back where you left
them. Tabs that play sound or have text you typed stay awake. The time and exceptions are in
Settings > Tabs.

**Address bar and command palette.** Suggestions from open tabs, bookmarks and history, ranked by how often
and how recently you used them. All of it happens on your computer; nothing you type is sent anywhere until
you press Enter. `yt cats`, `gh wry` or `!w rust` search a site directly, and you can add your own
keywords. Cmd+Shift+P opens the palette, Cmd+K finds a tab.

**Reading and saving.** Reader view (with read aloud), find in page, zoom remembered per site, picture in
picture, screenshots (visible part or whole page), save as PDF, print.

**Extensions.** Add extensions from the Chrome Web Store or Firefox Add-ons with *Add to Patina* in the
toolbar of their page, or in Settings > Extensions, also from a file or folder. WebKit runs them; their buttons and pop-ups are in the toolbar,
their keyboard shortcuts work, and Patina asks before giving them access. A small script fills in parts of the
Chrome and Firefox API that WebKit lacks. Updates arrive by themselves. User scripts work too, with the usual `@match`, `@include`,
`@exclude` and `@run-at` headers and simple `GM_` functions.

**Library.** Searchable history, bookmarks with folders (import and export as HTML), a download manager with
progress, cancel and retry, and a local backup file of your settings.

**After a crash or restart** your tabs come back. "Reopen tabs" in Settings brings back the session before.

**Customising.** Twelve themes and your own: pick the colours or take them from a picture, add a wallpaper, and
share the theme as a file (Settings > Appearance). One theme colours the toolbar, menus, Settings and the New Tab
page. Rounded page corners, toolbar layout, New Tab page and every keyboard shortcut can be changed too.

**Built-in pages:** `patina://settings`, `history`, `downloads`, `bookmarks`, `extensions`, `shortcuts`,
`clear-data`, `about`.

## Privacy and security

- Ads and trackers are blocked by WebKit itself, before anything is requested, and what ads leave behind is
  hidden. The rules come from EasyList, EasyPrivacy and uBlock Origin (see `assets/ublock-origin`), including
  their exceptions, and are compiled once, so blocking runs no script for them. You can add your own filters in
  Settings > Ad blocking. Strict mode blocks more. Click the shield to switch it
  off, Shift-click to pause it on the current site. It is not the full uBlock Origin engine.
- HTTPS is tried first. If a site does not offer it, Patina uses HTTP and says "Not secure".
- Private tabs share a temporary cookie jar that disappears with the last one, and leave no history.
- Camera, microphone, location and notifications can be set per site.
- Websites cannot use Patina's own functions: every message is checked against the page that sent it.
- Downloads are marked for Gatekeeper, like in other browsers.
- Your data is in `~/Library/Application Support/patina`, readable only by you. Damaged files are kept
  aside, never overwritten. The first profile is in that folder itself, the others are in `profiles/`.
- Profiles keep things apart, but are not locked: anyone using your computer account can open them all.

### What leaves your computer

Only the pages you open, plus:

- **Translate** opens the page through Google Translate, which is free but tells Google the page's address.
- **Discord status** is off by default and shows only that you are using Patina.
- Adding or updating an extension from a store downloads it from Google or Mozilla. Once a day Patina
  asks them for newer versions (*Keep extensions up to date* turns that off). Extensions can contact other servers
  themselves.
- Wallpapers from the photo folders load from their websites when you open a folder or choose one.

There are no accounts, telemetry, paid services or API keys.

## Limits

- Browser extensions need macOS 15.4 or newer. Some do not work, because WebKit lacks functions that Chrome or
  Firefox has. Known: Tampermonkey does not start (Violentmonkey does), and Bitwarden only works from Firefox
  Add-ons. They do not run in private tabs, cannot show notifications, and connections to other apps are not
  supported. User scripts without a header run in every page.
- Filter lists are part of Patina and are renewed with it (`scripts/update-filters.py`), not in the background.
- Passwords are left to the system. Whether AutoFill offers them depends on macOS; Patina never stores
  passwords. A password manager with its own app works beside it.
- There is no sync between computers; use the backup file.
- Certificate errors cannot be bypassed.
- Rounded page corners are only on macOS.
- The first profile cannot be deleted, only reset. Separate cookies per profile need macOS 14 or newer;
  before that, profiles share them.
- Profiles on Windows and Linux are written but not tested.
- Windows and Linux: no native context menus, screenshots, muting per tab by the system, isolated
  spaces, or resuming a tab's history after sleep.

## Command line

```
patina                    start Patina, or bring it to the front
patina <address|file>     open it, in the running Patina if there is one
patina --profile <name>   use this profile; also before an address or a command
patina --profiles         choose a profile
patina --guest            browse without leaving anything behind
patina reset [cookies|settings]    the first profile, unless --profile is given
patina quit | version | help
```

## Development

| File | Job |
|---|---|
| `main.rs`, `cli.rs`, `instance.rs` | start, command line, one running copy per profile |
| `app.rs`, `profiles.rs` | the profile window and which profile runs; the list of profiles |
| `browser.rs` | windows, tabs, groups, spaces, what the toolbar shows |
| `ipc.rs` | messages from web views and what each sender may do |
| `view.rs` | creates page views; pop-ups, downloads, permissions |
| `macos.rs`, `native.rs` | system features, and their stand-ins elsewhere |
| `settings.rs`, `omnibox.rs`, `suggest.rs` | saved data, address bar, suggestions |
| `blocker.rs`, `filters.rs` | block lists, and filters turned into WebKit rules |
| `extensions.rs`, `addons.rs`, `webext.rs` | installing extensions, their place in the browser, WebKit's engine |
| `compat.rs`, `compat.js` | fits Chrome and Firefox extensions to WebKit |
| `themes.rs` | your own themes and their wallpapers |
| `pages.rs`, `ui/` | toolbar, menu, palette and built-in pages |
| `newtab/` | New Tab page; run `python3 src/newtab/inline.py` after editing |

```sh
cargo test                                # unit tests
cargo build && python3 scripts/e2e.py     # drives the real browser with a throwaway profile
```

A Patina window appears briefly while the second one runs. It uses a control channel that exists only in
debug builds.

## Credits

Icons are from [Lucide](https://lucide.dev) (ISC, see `assets/lucide/LICENSE`).
