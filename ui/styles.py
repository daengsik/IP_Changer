from __future__ import annotations

import tkinter.font as tkfont
import ttkbootstrap as ttk
from ttkbootstrap.style import Colors


FONT_TITLE_SIZE = 18
FONT_HEADING_SIZE = 11
FONT_BODY_SIZE = 10
FONT_CAPTION_SIZE = 9
FONT_FOOTER_SIZE = 8


def _font_family(style: ttk.Style) -> str:
    try:
        return tkfont.nametofont("TkDefaultFont").actual("family")
    except Exception:
        return "Segoe UI"


def register_styles(style: ttk.Style | None = None) -> None:
    style = style or ttk.Style()
    fam = _font_family(style)

    style.configure("Title.TLabel",   font=(fam, FONT_TITLE_SIZE, "bold"))
    style.configure("Heading.TLabel", font=(fam, FONT_HEADING_SIZE, "bold"))
    style.configure("Body.TLabel",    font=(fam, FONT_BODY_SIZE))
    style.configure("Caption.TLabel", font=(fam, FONT_CAPTION_SIZE))
    style.configure("Footer.TLabel",  font=(fam, FONT_FOOTER_SIZE))

    style.configure("Mono.TLabel",
                    font=("Consolas", FONT_BODY_SIZE))

    style.configure("BadgeSuccess.TLabel",
                    foreground=style.colors.success,
                    font=(fam, FONT_CAPTION_SIZE, "bold"))
    style.configure("BadgeWarning.TLabel",
                    foreground=style.colors.warning,
                    font=(fam, FONT_CAPTION_SIZE, "bold"))
    style.configure("BadgeDanger.TLabel",
                    foreground=style.colors.danger,
                    font=(fam, FONT_CAPTION_SIZE, "bold"))
    style.configure("BadgeInfo.TLabel",
                    foreground=style.colors.info,
                    font=(fam, FONT_CAPTION_SIZE, "bold"))
    style.configure("BadgeSecondary.TLabel",
                    foreground=style.colors.secondary,
                    font=(fam, FONT_CAPTION_SIZE, "bold"))

    base_bg = style.colors.primary
    base_fg = style.colors.get_foreground("primary")
    active_bg = style.colors.secondary
    active_fg = style.colors.get_foreground("secondary")
    hover_bg = Colors.make_transparent(0.85, base_bg, style.colors.bg)

    style.configure("PresetCard.TFrame",
                    relief="raised", borderwidth=1,
                    background=base_bg)
    style.configure("PresetCardActive.TFrame",
                    relief="raised", borderwidth=2,
                    background=active_bg)
    style.configure("PresetCardHover.TFrame",
                    relief="raised", borderwidth=1,
                    background=hover_bg)

    style.configure("PresetCardName.TLabel",
                    font=(fam, FONT_BODY_SIZE, "bold"),
                    background=base_bg, foreground=base_fg)
    style.configure("PresetCardNameActive.TLabel",
                    font=(fam, FONT_BODY_SIZE, "bold"),
                    background=active_bg, foreground=active_fg)
    style.configure("PresetCardNameHover.TLabel",
                    font=(fam, FONT_BODY_SIZE, "bold"),
                    background=hover_bg, foreground=base_fg)

    style.configure("PresetCardIP.TLabel",
                    font=("Consolas", FONT_FOOTER_SIZE),
                    background=base_bg, foreground=base_fg)
    style.configure("PresetCardIPActive.TLabel",
                    font=("Consolas", FONT_FOOTER_SIZE),
                    background=active_bg, foreground=active_fg)
    style.configure("PresetCardIPHover.TLabel",
                    font=("Consolas", FONT_FOOTER_SIZE),
                    background=hover_bg, foreground=base_fg)
