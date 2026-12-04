from __future__ import annotations

import threading
from typing import TYPE_CHECKING, Callable, Optional

import ttkbootstrap as ttk
from ttkbootstrap.constants import *
from ttkbootstrap.dialogs import Messagebox

import network
import preset
from network import AdapterDetail

if TYPE_CHECKING:
    from ui.tab_manual import ManualTab


_NAME_MAX_CHARS = 12
_CARD_WIDTH = 150
_CARD_HEIGHT = 60


def _truncate(text: str, limit: int = _NAME_MAX_CHARS) -> str:
    text = text.strip()
    if len(text) <= limit:
        return text
    return text[: max(limit - 3, 1)].rstrip() + "..."


class PresetTab:
    def __init__(self, parent: ttk.Frame, manual_tab: "ManualTab"):
        self.manual_tab = manual_tab
        self.window: ttk.Window = parent.winfo_toplevel()
        self._cards: list[dict] = []
        self._on_change: Optional[Callable[[], None]] = None

        self._build_ui(parent)
        self.reload()

        self.manual_tab.add_listener(self._on_adapter_changed)

    def set_on_change(self, fn: Callable[[], None]) -> None:
        self._on_change = fn

    def _notify_change(self) -> None:
        if self._on_change is not None:
            try:
                self._on_change()
            except Exception:
                pass

    def _build_ui(self, parent: ttk.Frame):
        frame = ttk.Frame(parent, padding=(10, 10))
        frame.pack(fill=BOTH, expand=YES)

        top = ttk.Frame(frame)
        top.pack(fill=X, pady=(0, 4))

        ttk.Button(
            top, text="프리셋 편집",
            bootstyle=(SECONDARY, OUTLINE),
            command=self._open_edit_dialog,
        ).pack(side=RIGHT, padx=(8, 0))

        left = ttk.Frame(top)
        left.pack(side=LEFT, fill=X, expand=YES)

        self.adapter_lbl = ttk.Label(
            left, text="적용 대상: (수동 설정 탭에서 어댑터를 선택)",
            style="Caption.TLabel",
        )
        self.adapter_lbl.pack(anchor="w")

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
            parent, style="PresetCard.TFrame",
            width=_CARD_WIDTH, height=_CARD_HEIGHT,
        )
        # 텍스트 길이에 따라 카드 크기가 변하지 않도록 전파 차단
        outer.grid_propagate(False)

        name_lbl = ttk.Label(
            outer, text="", style="PresetCardName.TLabel",
            anchor=CENTER, justify=CENTER,
        )
        name_lbl.pack(fill=X, expand=YES, padx=4, pady=(10, 0))

        ip_lbl = ttk.Label(
            outer, text="", style="PresetCardIP.TLabel",
            anchor=CENTER, justify=CENTER,
        )
        ip_lbl.pack(fill=X, expand=YES, padx=4, pady=(0, 8))

        card = {"frame": outer, "name_lbl": name_lbl, "ip_lbl": ip_lbl, "active": False}

        for widget in (outer, name_lbl, ip_lbl):
            widget.configure(cursor="hand2")
            widget.bind("<Button-1>", lambda _e, i=idx: self._on_preset_click(i))
            widget.bind("<Enter>", lambda _e, c=card: self._on_card_enter(c))
            widget.bind("<Leave>", lambda _e, c=card: self._on_card_leave(c))

        return card

    def _on_card_enter(self, card: dict):
        if not card["active"]:
            card["frame"].configure(style="PresetCardHover.TFrame")
            card["name_lbl"].configure(style="PresetCardNameHover.TLabel")
            card["ip_lbl"].configure(style="PresetCardIPHover.TLabel")

    def _on_card_leave(self, card: dict):
        if not card["active"]:
            card["frame"].configure(style="PresetCard.TFrame")
            card["name_lbl"].configure(style="PresetCardName.TLabel")
            card["ip_lbl"].configure(style="PresetCardIP.TLabel")

    def reload(self):
        self._refresh_cards()
        self._update_adapter_summary()
        self._notify_change()

    def _refresh_cards(self):
        data = preset.load_presets()
        current_ip = self._current_ip()
        for i, card in enumerate(self._cards):
            if i >= len(data):
                continue
            p = data[i]
            name = _truncate(p["name"] or f"프리셋 {i + 1}")
            ip = p["ip_addr"] or "(비어 있음)"
            card["name_lbl"].configure(text=name)
            card["ip_lbl"].configure(text=ip)
            is_active = (
                bool(current_ip) and bool(p["ip_addr"])
                and current_ip == p["ip_addr"]
            )
            card["active"] = is_active
            card["frame"].configure(
                style="PresetCardActive.TFrame" if is_active else "PresetCard.TFrame")
            card["name_lbl"].configure(
                style="PresetCardNameActive.TLabel" if is_active else "PresetCardName.TLabel")
            card["ip_lbl"].configure(
                style="PresetCardIPActive.TLabel" if is_active else "PresetCardIP.TLabel")

    def _update_adapter_summary(self):
        adapter = self.manual_tab.current_adapter
        if not adapter:
            self.adapter_lbl.configure(
                text="적용 대상: (수동 설정 탭에서 어댑터를 선택)")
            return
        self.adapter_lbl.configure(text=f"적용 대상: {adapter}")

    def _current_ip(self) -> Optional[str]:
        cfg = self.manual_tab.get_current_config()
        return cfg.ip if cfg else None

    def _on_adapter_changed(self, _detail: AdapterDetail):
        self._refresh_cards()
        self._update_adapter_summary()

    def _on_preset_click(self, idx: int):
        adapter = self.manual_tab.current_adapter
        if not adapter:
            Messagebox.show_warning(
                "수동 설정 탭에서 어댑터를 먼저 선택하세요.", "경고")
            return

        data = preset.load_presets()
        if idx >= len(data):
            return

        p = data[idx]
        if not p["ip_addr"]:
            Messagebox.show_info(
                f"프리셋 {idx + 1} 은 등록되지 않았습니다.\n"
                "'프리셋 편집' 에서 값을 입력하세요.",
                "안내",
            )
            return

        before = self.manual_tab.get_current_config()
        dns_list = [p["dns"]] if p["dns"] else []

        threading.Thread(
            target=self._apply_thread,
            args=(adapter, p, dns_list, before),
            daemon=True,
        ).start()

    def _apply_thread(self, adapter: str, p: dict, dns_list: list[str], before):
        ok, msg = network.apply_static_ipv4(
            adapter, p["ip_addr"], p["subnet"], p["gateway"], dns_list,
        )
        if ok:
            preset.append_history({
                "action": "preset",
                "adapter": adapter,
                "preset_name": p["name"] or "",
                "before": network.ipconfig_to_dict(before),
                "after": {
                    "ip": p["ip_addr"], "subnet": p["subnet"],
                    "gateway": p["gateway"], "dns": dns_list,
                    "is_dhcp": False,
                },
            })
            self.window.after(150, self.manual_tab.refresh)
        else:
            self.window.after(
                0,
                lambda: Messagebox.show_error(f"프리셋 적용 실패:\n{msg}", "오류"),
            )

    def _open_edit_dialog(self):
        from ui.dialog_edit import PresetEditDialog

        dlg = PresetEditDialog(
            self.window,
            current_adapter=self.manual_tab.current_adapter,
            current_config=self.manual_tab.get_current_config(),
        )
        self.window.wait_window(dlg.top)
        self.reload()
