# Accessibility Statement

Bay is committed to being usable by developers with diverse abilities across
both the command-line interface (`bay`) and the native desktop application
(`Bay Desktop`).

## Accessibility Features

### Bay Desktop (`bay-desktop`)
- **Screen reader support:** Built with `eframe`/`egui` with the `accesskit`
  feature enabled, exposing UI controls, labels, and state changes to native
  Windows accessibility APIs (UI Automation / NVDA / Narrator).
- **Keyboard navigation:** Core views, tabs, and action controls are accessible
  via keyboard focus and standard navigation shortcuts.
- **Clear visual hierarchy:** Uses readable typography, clear status indicators
  paired with text labels (never relying on color alone), and consistent layout
  spacing.

### Bay CLI (`bay`)
- **Plain-text, deterministic output:** Supports standard `--format` templates
  and `--quiet` flags for screen readers, braille displays, and scripted workflows.
- **No mandatory TUI:** All container, image, volume, network, build, and Compose
  operations work cleanly in standard terminal emulators without requiring
  cursor-addressing graphics.

## Supported Environments

- **Windows 10 / 11 (x64)** with Windows Terminal, PowerShell, and WSL 2
- **Linux (x86_64)** terminals and Wayland/X11 desktop sessions

## Known Limitations

- Some complex table views in Bay Desktop may require additional keyboard
  shortcuts for rapid row-level actions; improvements are tracked incrementally.
- Streaming container logs in Bay Desktop do not yet offer configurable font
  scaling independent of the OS DPI scale.

## Reporting Accessibility Barriers

If you encounter an accessibility issue in Bay Desktop, the CLI, the installer,
or our documentation, please open an issue using our
[Bug Report](.github/ISSUE_TEMPLATE/bug_report.yml) template and include the
assistive technology, OS version, and steps to reproduce.
