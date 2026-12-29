from __future__ import annotations

import tkinter.font as tkfont
import ttkbootstrap as ttk
from ttkbootstrap.style import Colors


FONT_TITLE_SIZE = 18
FONT_HEADING_SIZE = 11
FONT_BODY_SIZE = 10
FONT_CAPTION_SIZE = 9
FONT_FOOTER_SIZE = 8

_STATUS_BADGE_MAP: dict[str, str] = {
    "up": "BadgeSuccess.TLabel",
    "disabled": "BadgeDanger.TLabel",
    "disconnected": "BadgeWarning.TLabel",
}


def status_badge_style(status: str) -> str:
    return _STATUS_BADGE_MAP.get((status or "").strip().lower(), "BadgeSecondary.TLabel")


def _font_family(style: ttk.Style) -> str:
    try:
        return tkfont.nametofont("TkDefaultFont").actual("family")
    except Exception:
        return "Segoe UI"


def register_styles(style: ttk.Style | None = None) -> None:
    style = style or ttk.Style()
    fam = _font_family(style)

    style.configure("Title.TLabel", font=(fam, FONT_TITLE_SIZE, "bold"))
    style.configure("Heading.TLabel", font=(fam, FONT_HEADING_SIZE, "bold"))
    style.configure(
        "ErrorTitle.TLabel",
        foreground=style.colors.danger,
        font=(fam, FONT_HEADING_SIZE, "bold"),
    )
    style.configure("Body.TLabel", font=(fam, FONT_BODY_SIZE))
    style.configure("Caption.TLabel", font=(fam, FONT_CAPTION_SIZE))
    style.configure("Footer.TLabel", font=(fam, FONT_FOOTER_SIZE))

    style.configure("Mono.TLabel", font=("Consolas", FONT_BODY_SIZE))

    style.configure(
        "BadgeSuccess.TLabel",
        foreground=style.colors.success,
        font=(fam, FONT_CAPTION_SIZE, "bold"),
    )
    style.configure(
        "BadgeWarning.TLabel",
        foreground=style.colors.warning,
        font=(fam, FONT_CAPTION_SIZE, "bold"),
    )
    style.configure(
        "BadgeDanger.TLabel",
        foreground=style.colors.danger,
        font=(fam, FONT_CAPTION_SIZE, "bold"),
    )
    style.configure(
        "BadgeInfo.TLabel",
        foreground=style.colors.info,
        font=(fam, FONT_CAPTION_SIZE, "bold"),
    )
    style.configure(
        "BadgeSecondary.TLabel",
        foreground=style.colors.secondary,
        font=(fam, FONT_CAPTION_SIZE, "bold"),
    )

    style.configure(
        "StatusInfo.TLabel",
        foreground=style.colors.fg,
        font=(fam, FONT_CAPTION_SIZE),
    )
    style.configure(
        "StatusSuccess.TLabel",
        foreground=style.colors.success,
        font=(fam, FONT_CAPTION_SIZE, "bold"),
    )
    style.configure(
        "StatusWarning.TLabel",
        foreground=style.colors.warning,
        font=(fam, FONT_CAPTION_SIZE, "bold"),
    )
    style.configure(
        "StatusDanger.TLabel",
        foreground=style.colors.danger,
        font=(fam, FONT_CAPTION_SIZE, "bold"),
    )

    base_bg = style.colors.primary
    base_fg = style.colors.get_foreground("primary")
    active_bg = style.colors.secondary
    active_fg = style.colors.get_foreground("secondary")
    hover_bg = Colors.make_transparent(0.85, base_bg, style.colors.bg)

    empty_bg = Colors.make_transparent(0.12, style.colors.secondary, style.colors.bg)
    empty_fg = style.colors.secondary
    empty_hover_bg = Colors.make_transparent(0.22, style.colors.secondary, style.colors.bg)
    empty_hover_fg = style.colors.fg

    disabled_bg = Colors.make_transparent(0.35, base_bg, style.colors.bg)
    disabled_fg = Colors.make_transparent(0.6, style.colors.fg, disabled_bg)

    style.configure(
        "PresetCard.TFrame",
        relief="raised",
        borderwidth=1,
        background=base_bg,
    )
    style.configure(
        "PresetCardActive.TFrame",
        relief="raised",
        borderwidth=2,
        background=active_bg,
    )
    style.configure(
        "PresetCardHover.TFrame",
        relief="raised",
        borderwidth=1,
        background=hover_bg,
    )
    style.configure(
        "PresetCardEmpty.TFrame",
        relief="groove",
        borderwidth=1,
        background=empty_bg,
    )
    style.configure(
        "PresetCardEmptyHover.TFrame",
        relief="groove",
        borderwidth=1,
        background=empty_hover_bg,
    )
    style.configure(
        "PresetCardDisabled.TFrame",
        relief="flat",
        borderwidth=1,
        background=disabled_bg,
    )

    style.configure(
        "PresetCardName.TLabel",
        font=(fam, FONT_BODY_SIZE, "bold"),
        background=base_bg,
        foreground=base_fg,
    )
    style.configure(
        "PresetCardNameActive.TLabel",
        font=(fam, FONT_BODY_SIZE, "bold"),
        background=active_bg,
        foreground=active_fg,
    )
    style.configure(
        "PresetCardNameHover.TLabel",
        font=(fam, FONT_BODY_SIZE, "bold"),
        background=hover_bg,
        foreground=base_fg,
    )
    style.configure(
        "PresetCardNameEmpty.TLabel",
        font=(fam, FONT_BODY_SIZE, "bold"),
        background=empty_bg,
        foreground=empty_fg,
    )
    style.configure(
        "PresetCardNameEmptyHover.TLabel",
        font=(fam, FONT_BODY_SIZE, "bold"),
        background=empty_hover_bg,
        foreground=empty_hover_fg,
    )
    style.configure(
        "PresetCardNameDisabled.TLabel",
        font=(fam, FONT_BODY_SIZE, "bold"),
        background=disabled_bg,
        foreground=disabled_fg,
    )

    style.configure(
        "PresetCardIP.TLabel",
        font=("Consolas", FONT_FOOTER_SIZE),
        background=base_bg,
        foreground=base_fg,
    )
    style.configure(
        "PresetCardIPActive.TLabel",
        font=("Consolas", FONT_FOOTER_SIZE),
        background=active_bg,
        foreground=active_fg,
    )
    style.configure(
        "PresetCardIPHover.TLabel",
        font=("Consolas", FONT_FOOTER_SIZE),
        background=hover_bg,
        foreground=base_fg,
    )
    style.configure(
        "PresetCardIPEmpty.TLabel",
        font=("Consolas", FONT_FOOTER_SIZE),
        background=empty_bg,
        foreground=empty_fg,
    )
    style.configure(
        "PresetCardIPEmptyHover.TLabel",
        font=("Consolas", FONT_FOOTER_SIZE),
        background=empty_hover_bg,
        foreground=empty_hover_fg,
    )
    style.configure(
        "PresetCardIPDisabled.TLabel",
        font=("Consolas", FONT_FOOTER_SIZE),
        background=disabled_bg,
        foreground=disabled_fg,
    )
