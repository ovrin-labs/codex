//! Zeno / Soliton & OVRIN Crescent ASCII branding and `xbox/cli`-style diagonal gold sweep animation.
//!
//! Zeno renders the Soliton emblem (a solid obsidian circle bisected by a diagonal OVRIN Gold
//! stripe) in the same 7-step shaded ASCII density ramp (`- = + * # % @`) and diagonal sweep
//! animation style. The singular OVRIN Crescent mark is preserved alongside it for reuse.

use std::io::IsTerminal;
use std::io::Write;
use std::time::Duration;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::text::Span;

use crate::color::blend;
use crate::terminal_palette;
use crate::terminal_palette::StdoutColorLevel;

/// Full 40x20 Soliton shaded ASCII mark (solid obsidian circle with diagonal OVRIN Gold stripe).
pub const SOLITON_FULL: &[&str] = &[
    "                 oooooo                 ",
    "           ooooo::::::::ooooo           ",
    "        ooo::::::::::::::::::ooo        ",
    "      oo:::::..............::==*##      ",
    "    ooo:::.................=**##%@%%    ",
    "   oo:::................==**#%%@%##**   ",
    "  oo:::...............=+*##%@%%##*==oo  ",
    " oo:::.............==**#%%@%##**=.:::oo ",
    " oo::............=+*##%%%%#**==....::oo ",
    " oo::.........==**##%%%##*+=.......::oo ",
    " oo::.......=+**#%%%##**==.........::oo ",
    " oo::....==+*##%%%#**+=............::oo ",
    " oo:::.=+**##%%##*+==.............:::oo ",
    "  oo==+**#%%##**+=...............:::oo  ",
    "   ++*##%%#**+==................:::oo   ",
    "    #%%##**+=.................:::ooo    ",
    "      **+==::..............:::::oo      ",
    "        ooo::::::::::::::::::ooo        ",
    "           ooooo::::::::ooooo           ",
    "                 oooooo                 ",
];

/// Compact 24x12 Soliton shaded ASCII mark for narrow viewports.
pub const SOLITON_COMPACT: &[&str] = &[
    "         oooooo         ",
    "     oo::::::::::oo     ",
    "   o::...........*#%@   ",
    "  o::.........=*#%@%#*  ",
    " o::........+*#%%#*=::o ",
    " o:......=*#%%#*+....:o ",
    " o:....+*#%%#*=......:o ",
    " o::=+*#%#*+........::o ",
    "  +*#%#*+=.........::o  ",
    "   %#*+...........::o   ",
    "     oo::::::::::oo     ",
    "         oooooo         ",
];

/// Full 40x20 OVRIN Crescent shaded ASCII mark (preserved for reuse).
pub const CRESCENT_FULL: &[&str] = &[
    "             +**#######***+             ",
    "         *###%%%%%%@@%%%%%###*+         ",
    "      +##%%%@@@@@@@@@@@@%%%%%###*+      ",
    "    +##%%@@@@@@@@@@@@@@@%%%%%%%##*=     ",
    "   *#%%@@@@@@%%%%########%%%%%%%%#**    ",
    "  *#%%@@@@%%%##*+      ++*###%%%%%%##*  ",
    " *#%%@@@%%##+              =*###%%%%#*+ ",
    "+##%@@%%##                    *##%%%%#*=",
    "*#%%%%%#*                      *##%%%#**",
    "##%%%%##                        *##%%##*",
    "##%%%%#*                        *##%%##*",
    "*##%%##*                        **#%%#*+",
    "=*#%%%#*+                      +*##%##*=",
    " **#%%##*+                    =*##%##*+ ",
    "  **#%%##*+                  +**#%##*+  ",
    "   +*##%##*+                +**#%##*+   ",
    "    =**####**=            =**####*+=    ",
    "      =***##**+          +**##**+=      ",
    "         +***#**+      +*****++         ",
    "            -=++**+  +++++=-            ",
];

/// Compact 24x12 OVRIN Crescent shaded ASCII mark for narrow viewports.
pub const CRESCENT_COMPACT: &[&str] = &[
    "      +*###%###**=      ",
    "    *#%@@@@@@@%%%%#*    ",
    "  *%%@@@@%%%%%%%%%%%#*  ",
    " #%@@%%#*      +*#%%%#* ",
    "*#%@%#            *#%%#+",
    "#%%%#              *#%#*",
    "#%%#*              *#%#*",
    "*#%#*              *#%#+",
    " *#%#*            *#%#* ",
    "  +###*=        =*##*+  ",
    "    +*#*+      +*#*+    ",
    "      -=**+  +*+=-      ",
];

/// Primary OVRIN Gold brand accent RGB (`#E2B44F`).
pub const OVRIN_GOLD_RGB: (u8, u8, u8) = (226, 180, 79);

/// Luminous champagne highlight swept across the crescent during startup animation.
const SWEEP_HIGHLIGHT_RGB: (u8, u8, u8) = (255, 249, 219);

/// Half-width of the diagonal illumination band (in `col + row * 2` units, modeled on `xbox/cli`).
const BAND_HALF_WIDTH: f32 = 7.0;

/// Duration of one diagonal sweep pass in standalone CLI banner mode.
const CLI_SWEEP_FRAMES: usize = 18;
const CLI_SWEEP_FRAME_MS: u64 = 38;

/// Map a density ramp glyph to its RGB color and bold flag.
///
/// Gold stripe / crescent ramp: `- = + * # % @`.
/// Obsidian disc ramp (Soliton solid black circle): `. : o`.
pub fn glyph_tone(ch: char) -> Option<((u8, u8, u8), bool)> {
    match ch {
        '.' => Some(((26, 28, 36), false)),
        ':' => Some(((44, 47, 58), false)),
        'o' => Some(((72, 76, 90), false)),
        '-' => Some(((108, 78, 24), false)),
        '=' => Some(((146, 108, 32), false)),
        '+' => Some(((184, 140, 44), false)),
        '*' => Some(((217, 169, 60), false)),
        '#' => Some(((237, 189, 54), true)),
        '%' => Some(((246, 205, 82), true)),
        '@' => Some(((255, 242, 184), true)),
        _ => None,
    }
}

/// Compute the RGB color and bold emphasis for a cell during the diagonal light-band sweep.
///
/// `sweep_progress` runs from `0.0` (unlit before sweep enters) through `1.0` (fully settled).
/// When `sweep_progress >= 1.0`, the glyph renders in its settled metallic gold shade.
pub fn shaded_sweep_color(
    ch: char,
    row: usize,
    col: usize,
    rows: usize,
    cols: usize,
    sweep_progress: f32,
    opacity: f32,
    background: (u8, u8, u8),
) -> Option<((u8, u8, u8), bool)> {
    let (base_rgb, base_bold) = glyph_tone(ch)?;
    let progress = sweep_progress.clamp(0.0, 1.0);
    let opacity = opacity.clamp(0.0, 1.0);

    let (lit_rgb, bold) = if progress >= 0.999 {
        (base_rgb, base_bold)
    } else {
        let max_diag = (cols.saturating_sub(1) + rows.saturating_sub(1) * 2) as f32;
        let band_center = -BAND_HALF_WIDTH + progress * (max_diag + 2.0 * BAND_HALF_WIDTH);
        let cell_diag = (col + row * 2) as f32;
        let delta = cell_diag - band_center;

        if delta > BAND_HALF_WIDTH {
            // Ahead of the sweep wave: faint engraved gold silhouette.
            (blend(base_rgb, background, 0.16), false)
        } else if delta.abs() <= BAND_HALF_WIDTH {
            // Inside the diagonal highlight wave: smooth cosine flare to warm white-gold.
            let t = 1.0 - (delta.abs() / BAND_HALF_WIDTH);
            let flare = t * t * (3.0 - 2.0 * t);
            let brightened = blend(SWEEP_HIGHLIGHT_RGB, base_rgb, 0.68 * flare);
            (brightened, true)
        } else {
            // Trailing edge has already been illuminated: settled metallic gold.
            (base_rgb, base_bold)
        }
    };

    let final_rgb = if opacity >= 0.999 {
        lit_rgb
    } else {
        blend(lit_rgb, background, opacity)
    };
    Some((final_rgb, bold))
}

/// Paint an ASCII emblem centered inside `area` on a `ratatui::Buffer`.
fn paint_emblem_in_buffer(
    full_grid: &[&str],
    compact_grid: &[&str],
    caption: &str,
    area: Rect,
    buffer: &mut Buffer,
    sweep_progress: f32,
    opacity: f32,
    color_level: StdoutColorLevel,
    background: (u8, u8, u8),
) {
    if area.is_empty() || area.intersection(buffer.area) != area {
        return;
    }

    let grid = if area.width >= 40 && area.height >= 20 {
        full_grid
    } else if area.width >= 24 && area.height >= 12 {
        compact_grid
    } else {
        return;
    };

    let rows = grid.len();
    let cols = grid.first().map_or(0, |line| line.chars().count());
    let show_caption = usize::from(area.height) >= rows + 1 && usize::from(area.width) >= 16;
    let total_rows = rows + usize::from(show_caption);
    let y_start = area.y + (area.height.saturating_sub(total_rows as u16)) / 2;
    let x_start = area.x + (area.width.saturating_sub(cols as u16)) / 2;

    for (r, line) in grid.iter().enumerate() {
        let y = y_start + r as u16;
        if y >= area.bottom() {
            break;
        }
        for (c, ch) in line.chars().enumerate() {
            let x = x_start + c as u16;
            if x >= area.right() {
                break;
            }
            let Some((rgb, bold)) =
                shaded_sweep_color(ch, r, c, rows, cols, sweep_progress, opacity, background)
            else {
                continue;
            };
            let cell = &mut buffer[(x, y)];
            cell.set_char(ch);
            let fg = terminal_palette::best_color_for_level(rgb, color_level);
            let mut style = Style::default().fg(fg);
            if bold {
                style = style.add_modifier(Modifier::BOLD);
            }
            if opacity < 0.45
                && matches!(
                    color_level,
                    StdoutColorLevel::Ansi16 | StdoutColorLevel::Unknown
                )
            {
                style = style.add_modifier(Modifier::DIM);
            }
            cell.set_style(style);
        }
    }

    if show_caption {
        let cap_len = caption.chars().count() as u16;
        let cap_y = y_start + rows as u16;
        if cap_y < area.bottom() && cap_len <= area.width {
            let cap_x = area.x + (area.width - cap_len) / 2;
            let cap_alpha = (opacity * sweep_progress.clamp(0.25, 1.0)).clamp(0.2, 0.95);
            let cap_rgb = blend(OVRIN_GOLD_RGB, background, cap_alpha);
            let fg = terminal_palette::best_color_for_level(cap_rgb, color_level);
            let style = Style::default().fg(fg).add_modifier(Modifier::BOLD);
            for (idx, ch) in caption.chars().enumerate() {
                let x = cap_x + idx as u16;
                if x < area.right() {
                    let cell = &mut buffer[(x, cap_y)];
                    cell.set_char(ch);
                    cell.set_style(style);
                }
            }
        }
    }
}

/// Paint the Soliton logo centered inside `area` on a `ratatui::Buffer` for Zeno.
///
/// Automatically picks the 40x20 full mark or the 24x12 compact mark based on `area`,
/// and draws a subtle `O V R I N  ·  Z E N O` caption beneath when vertical space allows.
pub fn paint_soliton_in_buffer(
    area: Rect,
    buffer: &mut Buffer,
    sweep_progress: f32,
    opacity: f32,
    color_level: StdoutColorLevel,
    background: (u8, u8, u8),
) {
    paint_emblem_in_buffer(
        SOLITON_FULL,
        SOLITON_COMPACT,
        "O V R I N  ·  Z E N O",
        area,
        buffer,
        sweep_progress,
        opacity,
        color_level,
        background,
    );
}

/// Paint the OVRIN Crescent centered inside `area` on a `ratatui::Buffer` (preserved for reuse).
#[allow(dead_code)]
pub fn paint_crescent_in_buffer(
    area: Rect,
    buffer: &mut Buffer,
    sweep_progress: f32,
    opacity: f32,
    color_level: StdoutColorLevel,
    background: (u8, u8, u8),
) {
    paint_emblem_in_buffer(
        CRESCENT_FULL,
        CRESCENT_COMPACT,
        "O V R I N",
        area,
        buffer,
        sweep_progress,
        opacity,
        color_level,
        background,
    );
}

/// Produce static `ratatui` lines of an emblem grid (settled tones).
fn emblem_ratatui_lines(grid: &[&str]) -> Vec<Line<'static>> {
    let color_level = terminal_palette::effective_stdout_color_level();
    grid.iter()
        .map(|row| {
            let mut spans = Vec::with_capacity(row.len());
            for ch in row.chars() {
                if let Some((rgb, bold)) = glyph_tone(ch) {
                    let fg = terminal_palette::best_color_for_level(rgb, color_level);
                    let mut style = Style::default().fg(fg);
                    if bold {
                        style = style.add_modifier(Modifier::BOLD);
                    }
                    spans.push(Span::styled(ch.to_string(), style));
                } else {
                    spans.push(Span::raw(" "));
                }
            }
            Line::from(spans)
        })
        .collect()
}

/// Produce static `ratatui` lines of the Soliton mark (settled obsidian + metallic gold).
#[allow(dead_code)]
pub fn soliton_ratatui_lines(compact: bool) -> Vec<Line<'static>> {
    emblem_ratatui_lines(if compact {
        SOLITON_COMPACT
    } else {
        SOLITON_FULL
    })
}

/// Produce static `ratatui` lines of the OVRIN Crescent (settled metallic gold; preserved for reuse).
#[allow(dead_code)]
pub fn crescent_ratatui_lines(compact: bool) -> Vec<Line<'static>> {
    emblem_ratatui_lines(if compact {
        CRESCENT_COMPACT
    } else {
        CRESCENT_FULL
    })
}

/// Format a single ANSI truecolor frame of the `xbox/cli`-style Zeno (Soliton) splash banner.
pub fn format_cli_banner_frame(
    model: &str,
    provider: &str,
    version: &str,
    sweep_progress: f32,
    compact: bool,
    side_by_side: bool,
) -> String {
    let grid = if compact {
        SOLITON_COMPACT
    } else {
        SOLITON_FULL
    };
    let rows = grid.len();
    let cols = grid.first().map_or(0, |line| line.chars().count());
    let bg = (11, 13, 18);

    let metadata: Vec<String> = vec![
        format!("\x1b[1;38;2;246;205;82mZENO\x1b[0m \x1b[38;2;150;142;122mv{version}\x1b[0m"),
        "\x1b[38;2;140;134;120mOVRIN local-first coding harness\x1b[0m".to_string(),
        "\x1b[38;2;72;58;32m──────────────────────────────────────────\x1b[0m".to_string(),
        format!("\x1b[38;2;126;118;100mmodel    \x1b[0m\x1b[1;38;2;246;205;82m{model}\x1b[0m"),
        format!("\x1b[38;2;126;118;100mprovider \x1b[0m\x1b[38;2;216;220;230m{provider}\x1b[0m"),
        "\x1b[38;2;126;118;100mcatalog  \x1b[0m\x1b[38;2;166;204;156mlocal-first (GPT gated on account sign-in)\x1b[0m".to_string(),
        "\x1b[38;2;126;118;100mremote   \x1b[0m\x1b[38;2;216;220;230m/remote or /collab → QR + mobile web UI\x1b[0m".to_string(),
        "\x1b[38;2;126;118;100mcommands \x1b[0m\x1b[38;2;160;166;180m/model  /remote  /status  /diff  /plan\x1b[0m".to_string(),
    ];

    let meta_start_row = rows.saturating_sub(metadata.len()) / 2;
    let mut out = String::with_capacity(rows * (cols * 20 + 64));

    for (r, line) in grid.iter().enumerate() {
        out.push_str("  ");
        for (c, ch) in line.chars().enumerate() {
            if let Some(((cr, cg, cb), bold)) =
                shaded_sweep_color(ch, r, c, rows, cols, sweep_progress, 1.0, bg)
            {
                if bold {
                    out.push_str(&format!("\x1b[1;38;2;{cr};{cg};{cb}m{ch}\x1b[0m"));
                } else {
                    out.push_str(&format!("\x1b[38;2;{cr};{cg};{cb}m{ch}\x1b[0m"));
                }
            } else {
                out.push(' ');
            }
        }
        if side_by_side
            && r >= meta_start_row
            && let Some(meta_line) = metadata.get(r - meta_start_row)
        {
            out.push_str("    ");
            out.push_str(meta_line);
        }
        out.push('\n');
    }

    if !side_by_side {
        out.push('\n');
        for meta_line in &metadata {
            out.push_str("  ");
            out.push_str(meta_line);
            out.push('\n');
        }
    }

    out
}

/// Print the `xbox/cli`-style OVRIN Crescent splash banner to stdout.
///
/// Plays a smooth ~700ms diagonal metallic gold light sweep on interactive terminals
/// unless `animated == false` or stdout is not a TTY.
pub fn print_cli_banner(
    model: &str,
    provider: &str,
    version: &str,
    animated: bool,
    compact: bool,
) -> std::io::Result<()> {
    let mut stdout = std::io::stdout().lock();
    let is_tty = std::io::stdout().is_terminal();
    let term_width = crossterm::terminal::size()
        .map(|(cols, _)| cols)
        .unwrap_or(100);
    let compact = compact || term_width < 46;
    let side_by_side = !compact && term_width >= 92;

    if animated && is_tty {
        let grid_rows = if compact {
            SOLITON_COMPACT.len()
        } else {
            SOLITON_FULL.len()
        };
        let total_lines = if side_by_side {
            grid_rows
        } else {
            grid_rows + 9
        };
        write!(stdout, "\x1b[?25l")?;
        for step in 0..=CLI_SWEEP_FRAMES {
            if step > 0 {
                write!(stdout, "\x1b[{total_lines}A\r")?;
            }
            let progress = step as f32 / CLI_SWEEP_FRAMES as f32;
            let frame = format_cli_banner_frame(
                model,
                provider,
                version,
                progress,
                compact,
                side_by_side,
            );
            write!(stdout, "{frame}")?;
            stdout.flush()?;
            if step < CLI_SWEEP_FRAMES {
                std::thread::sleep(Duration::from_millis(CLI_SWEEP_FRAME_MS));
            }
        }
        write!(stdout, "\x1b[?25h")?;
        stdout.flush()
    } else {
        let frame = format_cli_banner_frame(model, provider, version, 1.0, compact, side_by_side);
        write!(stdout, "{frame}")?;
        stdout.flush()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn soliton_and_crescent_grids_have_uniform_dimensions() {
        assert_eq!(SOLITON_FULL.len(), 20);
        for row in SOLITON_FULL {
            assert_eq!(row.chars().count(), 40);
        }
        assert_eq!(SOLITON_COMPACT.len(), 12);
        for row in SOLITON_COMPACT {
            assert_eq!(row.chars().count(), 24);
        }
        assert_eq!(CRESCENT_FULL.len(), 20);
        for row in CRESCENT_FULL {
            assert_eq!(row.chars().count(), 40);
        }
        assert_eq!(CRESCENT_COMPACT.len(), 12);
        for row in CRESCENT_COMPACT {
            assert_eq!(row.chars().count(), 24);
        }
    }

    #[test]
    fn sweep_progress_illuminates_and_settles() {
        let bg = (11, 13, 18);
        let early = shaded_sweep_color('@', 15, 30, 20, 40, 0.05, 1.0, bg).unwrap();
        let settled = shaded_sweep_color('@', 15, 30, 20, 40, 1.0, 1.0, bg).unwrap();
        assert!(settled.0.0 > early.0.0);
        assert!(settled.1);
    }

    #[test]
    fn buffer_paint_draws_soliton_and_zeno_caption() {
        let area = Rect::new(0, 0, 60, 21);
        let mut buf = Buffer::empty(area);
        paint_soliton_in_buffer(
            area,
            &mut buf,
            1.0,
            1.0,
            StdoutColorLevel::TrueColor,
            (11, 13, 18),
        );
        let rendered: String = (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("oooooo"));
        assert!(rendered.contains("Z E N O"));
    }

    #[test]
    fn buffer_paint_preserves_crescent() {
        let area = Rect::new(0, 0, 60, 21);
        let mut buf = Buffer::empty(area);
        paint_crescent_in_buffer(
            area,
            &mut buf,
            1.0,
            1.0,
            StdoutColorLevel::TrueColor,
            (11, 13, 18),
        );
        let rendered: String = (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("@@@@"));
        assert!(rendered.contains("O V R I N"));
    }

    #[test]
    fn cli_banner_frame_contains_metadata() {
        let frame = format_cli_banner_frame(
            "qwen4-35b-a3b-obliterated",
            "lmstudio",
            "0.177.4",
            1.0,
            false,
            true,
        );
        assert!(frame.contains("ZENO"));
        assert!(frame.contains("qwen4-35b-a3b-obliterated"));
        assert!(frame.contains("/remote"));
    }
}
