from __future__ import annotations

import tkinter as tk
from typing import TYPE_CHECKING, Callable, Optional

import ttkbootstrap as ttk
from ttkbootstrap.constants import *
from ttkbootstrap.dialogs import Messagebox

import network
import preset
from network import AdapterDetail

if TYPE_CHECKING:
    from app import IPChangerApp


_NAME_MAX_CHARS = 12
_CARD_WIDTH = 150
_CARD_HEIGHT = 60

_CARD_STYLES: dict[str, tuple[str, str, str]] = {
    "disabled": ("PresetCardDisabled.TFrame", "PresetCardNameDisabled.TLabel", "PresetCardIPDisabled.TLabel"),
    "active": ("PresetCardActive.TFrame", "PresetCardNameActive.TLabel", "PresetCardIPActive.TLabel"),
    "empty": ("PresetCardEmpty.TFrame", "PresetCardNameEmpty.TLabel", "PresetCardIPEmpty.TLabel"),
    "empty_hover": ("PresetCardEmptyHover.TFrame", "PresetCardNameEmptyHover.TLabel", "PresetCardIPEmptyHover.TLabel"),
    "normal": ("PresetCard.TFrame", "PresetCardName.TLabel", "PresetCardIP.TLabel"),
    "hover": ("PresetCardHover.TFrame", "PresetCardNameHover.TLabel", "PresetCardIPHover.TLabel"),
}


def _truncate(text: str, limit: int = _NAME_MAX_CHARS) -> str:
    text = text.strip()
    if len(text) <= limit:
        return text
    return text[: max(limit - 3, 1)].rstrip() + "..."


class PresetTab:
    def __init__(self, parent: ttk.Frame, app: "IPChangerApp"):
        self.app = app
        self.window: ttk.Window = parent.winfo_toplevel()
        self._cards: list[dict] = []
        self._busy = False
        self._context_menu: Optional[tk.Menu] = None
        self._on_change: Optional[Callable[[], None]] = None

        self._build_ui(parent)
        self.reload()

    def set_on_change(self, fn: Callable[[], None]) -> None:
        self._on_change = fn

    def _notify_change(self) -> None:
        if self._on_change is not None:
            try:
                self._on_change()
            except Exception:
                pass

    def _build_ui(self, parent: ttk.Frame) -> None:
        frame = ttk.Frame(parent, padding=(10, 10))
        frame.pack(fill=BOTH, expand=YES)

        top = ttk.Frame(frame)
        top.pack(fill=X, pady=(0, 6))

        ttk.Label(
            top,
            text="클릭하여 적용 · 우클릭으로 슬롯 편집",
            style="Caption.TLabel",
        ).pack(side=LEFT, anchor="w")

        self.edit_btn = ttk.Button(
            top,
            text="프리셋 편집",
            bootstyle=(SECONDARY, OUTLINE),
            command=self._open_edit_dialog,
        )
        self.edit_btn.pack(side=RIGHT, padx=(8, 0))

        ttk.Separator(frame).pack(fill=X, pady=(0, 8))

        grid = ttk.Frame(frame)
        grid.pack(fill=BOTH, expand=YES)

        for col in range(3):
            grid.columnconfigure(col, weight=1, uniform="preset_col")
        for row in range(4):
            grid.rowconfigure(row, weight=1, uniform="preset_row")

        for idx in range(12):
            row, col = divmod(idx, 3)
            card = self._make_preset_card(grid, idx)
            card["frame"].grid(row=row, column=col, padx=4, pady=4, sticky="nsew")
            self._cards.append(card)

    def _make_preset_card(self, parent: ttk.Frame, idx: int) -> dict:
        outer = ttk.Frame(
            parent,
            style="PresetCardEmpty.TFrame",
            width=_CARD_WIDTH,
            height=_CARD_HEIGHT,
        )
        # 텍스트 길이에 따라 카드 크기가 변하지 않도록 전파 차단
        outer.grid_propagate(False)

        name_lbl = ttk.Label(
            outer,
            text="",
            style="PresetCardNameEmpty.TLabel",
            anchor=CENTER,
            justify=CENTER,
        )
        name_lbl.pack(fill=X, expand=YES, padx=4, pady=(10, 0))

        ip_lbl = ttk.Label(
            outer,
            text="",
            style="PresetCardIPEmpty.TLabel",
            anchor=CENTER,
            justify=CENTER,
        )
        ip_lbl.pack(fill=X, expand=YES, padx=4, pady=(0, 8))

        card = {
            "idx": idx,
            "frame": outer,
            "name_lbl": name_lbl,
            "ip_lbl": ip_lbl,
            "active": False,
            "empty": True,
        }

        for widget in (outer, name_lbl, ip_lbl):
            widget.configure(cursor="hand2")
            widget.bind("<Button-1>", lambda _e, i=idx: self._on_preset_click(i))
            widget.bind("<Button-3>", lambda e, i=idx: self._on_preset_right_click(e, i))
            widget.bind("<Enter>", lambda _e, c=card: self._apply_card_style(c, hovered=True))
            widget.bind("<Leave>", lambda _e, c=card: self._apply_card_style(c, hovered=False))

        return card

    def _card_style_key(self, card: dict, hovered: bool = False) -> str:
        if self._busy:
            return "disabled"
        if card["active"]:
            return "active"
        if card["empty"]:
            return "empty_hover" if hovered else "empty"
        return "hover" if hovered else "normal"

    def _apply_card_style(self, card: dict, hovered: bool = False) -> None:
        frame_style, name_style, ip_style = _CARD_STYLES[self._card_style_key(card, hovered)]
        card["frame"].configure(style=frame_style)
        card["name_lbl"].configure(style=name_style)
        card["ip_lbl"].configure(style=ip_style)

    def reload(self) -> None:
        self._refresh_cards()
        self._notify_change()

    def refresh_styles(self) -> None:
        for card in self._cards:
            self._apply_card_style(card, hovered=False)

    def set_busy(self, busy: bool) -> None:
        self._busy = busy
        self.edit_btn.configure(state=(DISABLED if busy else NORMAL))
        cursor = "" if busy else "hand2"
        for card in self._cards:
            for widget in (card["frame"], card["name_lbl"], card["ip_lbl"]):
                widget.configure(cursor=cursor)
            self._apply_card_style(card, hovered=False)

    def on_adapter_detail(self, _detail: Optional[AdapterDetail]) -> None:
        self._refresh_cards()

    def _refresh_cards(self) -> None:
        data = preset.load_presets()
        current_ip = self._current_ip()
        for i, card in enumerate(self._cards):
            if i >= len(data):
                continue
            p = data[i]
            is_empty = not bool(p["ip_addr"])
            name = _truncate(p["name"] or f"프리셋 {i + 1}")
            ip = p["ip_addr"] or "(비어 있음)"
            card["name_lbl"].configure(text=name)
            card["ip_lbl"].configure(text=ip)
            card["empty"] = is_empty
            card["active"] = bool(current_ip) and not is_empty and current_ip == p["ip_addr"]
            self._apply_card_style(card, hovered=False)

    def _current_ip(self) -> Optional[str]:
        cfg = self.app.get_current_config()
        return cfg.ip if cfg else None

    def _on_preset_click(self, idx: int) -> None:
        if self._busy:
            return
        data = preset.load_presets()
        if idx >= len(data):
            return

        p = data[idx]
        if not p["ip_addr"]:
            self._open_single_edit(idx)
            return

        if not self.app.current_adapter:
            Messagebox.show_warning("상단에서 어댑터를 먼저 선택하세요.", "경고")
            return

        dns_list = [p["dns"]] if p["dns"] else []
        err, warn = network.validate_ipv4_config(
            p["ip_addr"], p["subnet"], p["gateway"], dns_list,
        )
        if err:
            Messagebox.show_warning(err, "프리셋 오류")
            return
        if warn:
            ans = Messagebox.yesno(warn, "경고")
            if str(ans).strip().lower() not in ("yes", "예", "y"):
                return

        self.app.apply_static(
            p["ip_addr"],
            p["subnet"],
            p["gateway"],
            dns_list,
            action="preset",
            preset_name=p["name"] or f"프리셋 {idx + 1}",
        )

    def _on_preset_right_click(self, event, idx: int) -> None:
        if self._busy:
            return
        data = preset.load_presets()
        if idx >= len(data):
            return

        p = data[idx]
        cfg = self.app.get_current_config()
        has_cfg_ip = bool(cfg and cfg.ip)
        has_any = any(bool(p.get(k)) for k in ("name", "ip_addr", "subnet", "gateway", "dns"))

        if self._context_menu is not None:
            try:
                self._context_menu.destroy()
            except Exception:
                pass
        menu = tk.Menu(self.window, tearoff=False)
        self._context_menu = menu
        menu.add_command(
            label="이 슬롯 편집",
            command=lambda i=idx: self._open_single_edit(i),
        )
        menu.add_command(
            label="현재 어댑터 IP로 저장",
            state=(NORMAL if has_cfg_ip else DISABLED),
            command=lambda i=idx: self._save_current_to_slot(i),
        )
        menu.add_command(
            label="슬롯 비우기",
            state=(NORMAL if has_any else DISABLED),
            command=lambda i=idx: self._clear_slot(i),
        )
        try:
            menu.tk_popup(event.x_root, event.y_root)
        finally:
            menu.grab_release()

    def _open_single_edit(self, idx: int) -> None:
        from ui.dialog_edit import SinglePresetDialog

        dlg = SinglePresetDialog(
            self.window,
            idx,
            current_adapter=self.app.current_adapter,
            current_config=self.app.get_current_config(),
        )
        self.window.wait_window(dlg.top)
        if dlg.saved:
            self.reload()

    def _save_current_to_slot(self, idx: int) -> None:
        cfg = self.app.get_current_config()
        if not (cfg and cfg.ip):
            return
        err, _warn = network.validate_ipv4_config(
            cfg.ip, cfg.subnet, cfg.gateway, [cfg.primary_dns] if cfg.primary_dns else [],
        )
        if err:
            Messagebox.show_warning(err, "저장 불가")
            return
        data = preset.load_presets()
        if idx >= len(data):
            return
        existing_name = data[idx].get("name") or f"프리셋 {idx + 1}"
        data[idx] = {
            "name": existing_name,
            "ip_addr": cfg.ip,
            "subnet": cfg.subnet,
            "gateway": cfg.gateway,
            "dns": cfg.primary_dns,
        }
        try:
            preset.save_presets(data)
            self.reload()
            self.app.set_status(
                f"프리셋 {idx + 1}에 현재 IP ({cfg.ip})를 저장했습니다.",
                "success",
            )
        except OSError as e:
            Messagebox.show_error(f"저장 실패:\n{e}", "오류")

    def _clear_slot(self, idx: int) -> None:
        data = preset.load_presets()
        if idx >= len(data):
            return
        data[idx] = {
            "name": "",
            "ip_addr": "",
            "subnet": "",
            "gateway": "",
            "dns": "",
        }
        try:
            preset.save_presets(data)
            self.reload()
            self.app.set_status(f"프리셋 {idx + 1}을(를) 비웠습니다.", "info")
        except OSError as e:
            Messagebox.show_error(f"저장 실패:\n{e}", "오류")

    def _open_edit_dialog(self) -> None:
        if self._busy:
            return
        from ui.dialog_edit import PresetEditDialog

        dlg = PresetEditDialog(
            self.window,
            current_adapter=self.app.current_adapter,
            current_config=self.app.get_current_config(),
        )
        self.window.wait_window(dlg.top)
        self.reload()
