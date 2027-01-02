# Noctalia Shell Template for Sonde

Live-sync Sonde's palette with Noctalia Shell (Linux).

## Setup

1. Copy `template.toml` and `sonde.json.template` into:
   `~/.config/noctalia/templates/sonde/`
2. Enable the `sonde` template in Noctalia Settings → Templates (or run `noctalia msg templates-apply`).
3. In Sonde, open **Preferences → Appearance → Noctalia / External Palette (Linux)** and enable **Follow Noctalia theme file**.
   - **Follow Noctalia dark/light mode** switches Sonde's light/dark polarity to match Noctalia.
   - **Noctalia primary overrides album/backdrop adaptive accent** chooses whether Noctalia's `primary` color beats playing album-cover / backdrop accent extraction.

Noctalia writes `$XDG_CONFIG_HOME/sonde/noctalia-theme.json` (fallback: `~/.config/sonde/noctalia-theme.json`), and Sonde hot-reloads changes automatically without restarting.
