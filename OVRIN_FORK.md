# Zeno (`ovrin-labs/codex`)

OVRIN Labs' local-first coding harness based on [OpenAI Codex CLI](https://github.com/openai/codex) (`rust-v0.177.4`), tailored for local MoE coding workflows centered on **OBLITERATUS Qwen4**, Soliton emblem branding, GPT-plan model gating, and zero-app browser remote control.

## Key Customizations

### 1. Soliton Emblem & Gold Sweep Animation (`xbox/cli`-style)
- Replaces the upstream empty-state/welcome graphic with the **Soliton emblem** (a solid obsidian circle bisected by a diagonal OVRIN Gold stripe) shaded across a 7-step metallic ASCII density ramp (`- = + * # % @` over `. : o` obsidian) in truecolor OVRIN Gold (`#6C4E18` → `#EDBD36` → `#FFF2B8`). The singular OVRIN Crescent mark is preserved in `tui/src/ovrin_branding.rs` for reuse.
- Runs a smooth diagonal light-band sweep (`col + row * 2`) on startup and whenever you click the emblem in the TUI.
- Automatically adapts between the full `40×20` mark and the compact `24×12` mark for narrow terminals, with graceful TrueColor → 256-color → 16-color fallback.
- Includes a standalone splash command:
  ```bash
  zeno banner           # animated diagonal gold sweep (on TTY)
  zeno banner --static  # settled frame for scripts / preview
  zeno banner --compact # compact 24x12 mark
  ```
- Updates the TUI accent palette and session header (`⊘ Zeno`) to OVRIN Gold while surfacing active model + reasoning effort right at the top.

### 2. Local-First Model Catalog & GPT-Plan Account Gating
- **GPT pruning by default:** OpenAI cloud models (`gpt-*`, `codex-*`, `o1*`, `o3*`, `o4*`, `chatgpt-*`) are pruned from the default `/model` view whenever you are **not** signed into a ChatGPT / GPT plan account.
- **Automatic restoration on GPT sign-in:** Signing into a ChatGPT / GPT plan account immediately restores the GPT catalog alongside OVRIN's local models (or set `OVRIN_SHOW_OPENAI_MODELS=1` to opt in manually).
- **OBLITERATUS Qwen4 built-in defaults:**
  - `qwen4-35b-a3b-obliterated` (`Qwen4-35B-A3B-OBLITERATED (Local)`, priority `-20`, default): `524,288` context window, `420,000` auto-compact limit, `freeform` `apply_patch`, parallel tool calls enabled, reasoning summaries disabled, `low` default effort (with `none / low / medium / high / xhigh`), and concise local-first system instructions with zero cloud-tool hallucinations.
  - `qwen4-35b-a3b` (`Qwen4-35B-A3B (Local)`, priority `-10`): `262,144` context window.
  - Built-in local providers: `lmstudio` (`http://127.0.0.1:1234/v1`, Responses API, default when no `OPENAI_API_KEY` or explicit provider is set) and `qwen4-local` / `ovrin-local` (`http://127.0.0.1:8094/v1`, Responses API). User `[model_providers.*]` entries in `~/.codex/config.toml` cleanly override built-in local endpoints.
  - Local providers default `hide_agent_reasoning = true` and skip the OpenAI sign-in wall automatically.

### 3. Pi-Style Remote Browser Control (`/remote` & `/collab`)
- Inspired by WhatsApp Web's outbound-relay QR pairing and `oh-my-pi`'s `/collab`: run `/remote` (or alias `/collab`) inside any live Codex TUI session to bridge your terminal to your phone browser over **5G / LTE / any Wi-Fi anywhere** — zero VPNs, zero Tailscale, zero same-Wi-Fi requirement, zero router port forwarding, and zero phone app installs.
- Renders a **scannable Unicode half-block QR code** (pure-Rust ISO/IEC 18004 encoder) and clickable HTTPS URL directly in the terminal.
- **Slash commands:**
  - `/remote` or `/collab` — start (or re-display) a **Full Control** outbound HTTPS session (stream live output, send prompts, and stop/interrupt turns from your phone or laptop browser anywhere).
  - `/remote view` — show a **View-Only** QR code and link (live mirror, prompt & interrupt endpoints return `403 Forbidden`).
  - `/remote lan` — explicitly bind local Wi-Fi/LAN only (for offline networks without internet).
  - `/remote status` — show active URL, transport, connected client count, and QR code.
  - `/remote stop` — tear down the outbound tunnel, stop the local server, and revoke all session tokens.
- **Zero-VPN outbound transport priority:**
  1. `OVRIN_REMOTE_PUBLIC_URL` (your own first-party HTTPS relay / domain, e.g. `https://remote.ovrinlabs.ca`)
  2. Built-in **outbound-only HTTPS reverse tunnel** (`cloudflared` if installed, or system OpenSSH `ssh -R` — works immediately on cellular/5G with zero setup; set `OVRIN_REMOTE_SSH_TARGET` to route through your own SSH host if desired)
  3. `/remote lan` explicit offline Wi-Fi fallback
- Local server binds `127.0.0.1` in outbound tunnel mode, requires a 192-bit random token carried only in the URL `#token=` fragment (never sent in HTTP request lines), and cleanly terminates the tunnel on `/remote stop` or exit.

## Building from Source

```bash
cd codex-rs
cargo build --release -p codex-cli
```

See [ovrin/config.example.toml](ovrin/config.example.toml) for a sample `~/.codex/config.toml`.
