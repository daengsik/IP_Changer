from __future__ import annotations

from typing import Optional

import ttkbootstrap as ttk
from ttkbootstrap.constants import *
from ttkbootstrap.dialogs import Messagebox

import network
import preset
from network import IPConfig


_IP_FIELDS = {"ip_addr", "subnet", "gateway", "dns"}
_LABELS = [
    ("이름",       "name"),
    ("IP 주소",    "ip_addr"),
    ("서브넷",     "subnet"),
    ("게이트웨이", "gateway"),
    ("DNS",        "dns"),
]
_LBL_W = 10


def _validate_ip_key(value: str, _char: str) -> bool:
    # 멀티 문자 삽입/붙여넣기 허용을 위해 변경 후 전체 값(%P) 기준으로 검증
    if not value:
        return True
    parts = value.split(".")
    if len(parts) > 4:
        return False
    for part in parts:
        if part and (not part.isdigit() or int(part) > 255):
            return False
    return True


def _validate_preset_row(row_idx: int, row: dict) -> Optional[str]:
    ip = str(row.get("ip_addr") or "").strip()
    subnet = str(row.get("subnet") or "").strip()
    gateway = str(row.get("gateway") or "").strip()
    dns = str(row.get("dns") or "").strip()

    if not (ip or subnet or gateway or dns):
        return None

    if ip:
        err, _warn = network.validate_ipv4_config(
            ip, subnet, gateway, [dns] if dns else [],
        )
        if err:
            return f"프리셋 {row_idx + 1}: {err}"
        return None

    if subnet and (
        not network.is_valid_subnet(subnet)
        or network.subnet_to_prefix(subnet) in (0, 32)
    ):
        return f"프리셋 {row_idx + 1}: 서브넷 마스크가 올바르지 않습니다. (예: 255.255.255.0)"
    if gateway and not network.is_valid_ip(gateway):
        return f"프리셋 {row_idx + 1}: 기본 게이트웨이 IP 형식이 올바르지 않습니다."
    if dns and not network.is_valid_ip(dns):
        return f"프리셋 {row_idx + 1}: DNS 주소 형식이 올바르지 않습니다: {dns}"
    return None


def _make_field_widget(parent: ttk.Frame, key: str, vcmd) -> ttk.Entry:
    if key == "subnet":
        return ttk.Combobox(
            parent,
            values=network.COMMON_SUBNETS,
            validate="key",
            validatecommand=vcmd,
        )
    if key in _IP_FIELDS:
        return ttk.Entry(parent, validate="key", validatecommand=vcmd)
    return ttk.Entry(parent)


def _center_toplevel(top: ttk.Toplevel, parent: ttk.Window, max_h_ratio: float = 0.85) -> None:
    top.update_idletasks()
    req_w = top.winfo_reqwidth()
    req_h = top.winfo_reqheight()
    sw = top.winfo_screenwidth()
    sh = top.winfo_screenheight()
    w = min(req_w, int(sw * 0.9))
    h = min(req_h, int(sh * max_h_ratio))
    try:
        px = parent.winfo_rootx()
        py = parent.winfo_rooty()
        pw = parent.winfo_width()
        ph = parent.winfo_height()
        x = max(0, min(px + (pw - w) // 2, sw - w))
        y = max(0, min(py + (ph - h) // 2, sh - h))
    except Exception:
        x = max(0, (sw - w) // 2)
        y = max(0, (sh - h) // 2)
    top.geometry(f"{w}x{h}+{x}+{y}")


class PresetEditDialog:
    def __init__(
        self,
        parent: ttk.Window,
        current_adapter: Optional[str] = None,
        current_config: Optional[IPConfig] = None,
    ):
        self._parent = parent
        self.top = ttk.Toplevel(parent)
        self.top.title("프리셋 편집")
        self.top.transient(parent)
        self.top.grab_set()

        self._current_adapter = current_adapter
        self._current_config = current_config

        self.top.resizable(False, True)

        self._row_entries: list[dict[str, ttk.Entry]] = []
        self._row_lbls: list[ttk.Label] = []
        self._row_dirty: list[bool] = [False] * 12
        self._original: list[dict] = []

        self._canvas: Optional[ttk.Canvas] = None
        self._mousewheel_bound = False

        self._build_ui()
        self._load_data()
        self._autosize()

        self.top.protocol("WM_DELETE_WINDOW", self._on_cancel)
        self.top.bind("<Escape>", lambda _e: self._on_cancel())
        self.top.bind("<Destroy>", lambda _e: self._unbind_mousewheel())

    def _autosize(self):
        _center_toplevel(self.top, self._parent, max_h_ratio=0.85)

    def _build_ui(self):
        vcmd = (self.top.register(self._validate_ip), "%P", "%S")
        can_fill = bool(self._current_config and self._current_config.ip)

        head = ttk.Frame(self.top, padding=(10, 8, 10, 4))
        head.pack(fill=X)
        head.columnconfigure(1, weight=1)

        ttk.Label(head, text="현재 어댑터:", style="Caption.TLabel").grid(
            row=0, column=0, sticky="w", padx=(0, 6),
        )
        adapter_text = self._current_adapter or "(선택되지 않음)"
        ttk.Label(head, text=adapter_text, style="Body.TLabel").grid(
            row=0, column=1, sticky="w",
        )

        ttk.Label(head, text="현재 IP:", style="Caption.TLabel").grid(
            row=1, column=0, sticky="w", padx=(0, 6), pady=(2, 0),
        )
        if self._current_config and self._current_config.ip:
            cfg = self._current_config
            mode = "DHCP" if cfg.is_dhcp else "정적"
            cur_text = (
                f"{cfg.ip}  /  {cfg.subnet}  /  GW {cfg.gateway}"
                f"  ({mode})"
            )
        else:
            cur_text = "—"
        ttk.Label(head, text=cur_text, style="Body.TLabel").grid(
            row=1, column=1, sticky="w", pady=(2, 0),
        )

        ttk.Separator(self.top).pack(fill=X)

        container = ttk.Frame(self.top)
        container.pack(fill=BOTH, expand=YES, padx=8, pady=(8, 0))

        scrollbar = ttk.Scrollbar(container, orient="vertical")
        scrollbar.pack(side=RIGHT, fill=Y)

        canvas = ttk.Canvas(container, highlightthickness=0, yscrollcommand=scrollbar.set)
        canvas.pack(side=LEFT, fill=BOTH, expand=YES)
        scrollbar.configure(command=canvas.yview)
        self._canvas = canvas

        self._scroll_frame = ttk.Frame(canvas)
        self._scroll_frame.bind(
            "<Configure>",
            lambda _e: canvas.configure(scrollregion=canvas.bbox("all")),
        )
        frame_id = canvas.create_window((0, 0), window=self._scroll_frame, anchor="nw")
        canvas.bind(
            "<Configure>",
            lambda e: canvas.itemconfig(frame_id, width=e.width),
        )

        # bind_all 전역 바인딩 누수 방지를 위해 enter/leave 및 destroy에서 해제
        def _wheel(ev):
            canvas.yview_scroll(int(-1 * (ev.delta / 120)), "units")

        def _on_enter(_e):
            canvas.bind_all("<MouseWheel>", _wheel)
            self._mousewheel_bound = True

        def _on_leave(_e):
            self._unbind_mousewheel()

        canvas.bind("<Enter>", _on_enter)
        canvas.bind("<Leave>", _on_leave)

        for i in range(12):
            grp = ttk.LabelFrame(self._scroll_frame, text=f"프리셋 {i + 1}")
            grp.pack(fill=X, padx=6, pady=4)

            head_row = ttk.Frame(grp)
            head_row.pack(fill=X, padx=8, pady=(4, 2))

            lbl = ttk.Label(head_row, text="", style="Caption.TLabel")
            lbl.pack(side=LEFT)
            self._row_lbls.append(lbl)

            fill_btn = ttk.Button(
                head_row,
                text="현재값 채우기",
                bootstyle=(INFO, OUTLINE),
                command=lambda idx=i: self._fill_from_current(idx),
                state=(NORMAL if can_fill else DISABLED),
            )
            fill_btn.pack(side=RIGHT)

            grp_inner = ttk.Frame(grp)
            grp_inner.pack(fill=X, padx=8, pady=(2, 6))
            grp_inner.columnconfigure(1, weight=1)

            entries: dict[str, ttk.Entry] = {}
            for row_idx, (label_text, key) in enumerate(_LABELS):
                ttk.Label(
                    grp_inner,
                    text=label_text,
                    width=_LBL_W,
                    anchor="w",
                    style="Body.TLabel",
                ).grid(row=row_idx, column=0, sticky="w", padx=(0, 6), pady=2)

                ent = _make_field_widget(grp_inner, key, vcmd)
                ent.grid(row=row_idx, column=1, sticky="ew", pady=2)
                ent.bind(
                    "<KeyRelease>",
                    lambda _ev, idx=i: self._mark_dirty(idx),
                )
                if key == "subnet":
                    ent.bind(
                        "<<ComboboxSelected>>",
                        lambda _ev, idx=i: self._mark_dirty(idx),
                    )
                if key == "ip_addr":
                    ent.bind(
                        "<FocusOut>",
                        lambda _ev, idx=i: self._on_ip_focus_out(idx),
                    )
                entries[key] = ent

            self._row_entries.append(entries)

        ttk.Separator(self.top, orient=HORIZONTAL).pack(fill=X, side=BOTTOM)

        btn_bar = ttk.Frame(self.top, padding=(8, 6))
        btn_bar.pack(fill=X, side=BOTTOM)

        ttk.Button(
            btn_bar,
            text="저장",
            bootstyle=PRIMARY,
            width=10,
            command=self._save,
        ).pack(side=RIGHT, padx=(8, 0))

        ttk.Button(
            btn_bar,
            text="취소",
            bootstyle=(SECONDARY, OUTLINE),
            width=10,
            command=self._on_cancel,
        ).pack(side=RIGHT)

    def _unbind_mousewheel(self):
        if self._mousewheel_bound and self._canvas is not None:
            try:
                self._canvas.unbind_all("<MouseWheel>")
            except Exception:
                pass
            self._mousewheel_bound = False

    def _load_data(self):
        data = preset.load_presets()
        self._original = [dict(d) for d in data]
        for i, entries in enumerate(self._row_entries):
            if i < len(data):
                for key, entry in entries.items():
                    entry.delete(0, END)
                    entry.insert(0, data[i].get(key, ""))
            self._row_dirty[i] = False
            self._row_lbls[i].configure(text="")

    def _on_ip_focus_out(self, idx: int) -> None:
        e = self._row_entries[idx]
        ip = e["ip_addr"].get().strip()
        if network.is_valid_ip(ip) and not e["subnet"].get().strip():
            e["subnet"].insert(0, "255.255.255.0")
            self._mark_dirty(idx)

    def _fill_from_current(self, idx: int):
        if not (self._current_config and self._current_config.ip):
            return
        cfg = self._current_config
        e = self._row_entries[idx]

        def set_entry(entry: ttk.Entry, value: str):
            entry.delete(0, END)
            entry.insert(0, value)

        set_entry(e["ip_addr"], cfg.ip)
        set_entry(e["subnet"], cfg.subnet)
        set_entry(e["gateway"], cfg.gateway)
        set_entry(e["dns"], cfg.primary_dns)
        self._mark_dirty(idx)

    def _mark_dirty(self, idx: int):
        self._row_dirty[idx] = True
        self._row_lbls[idx].configure(
            text="● 변경됨",
            style="BadgeWarning.TLabel",
        )

    def _has_unsaved_changes(self) -> bool:
        return any(self._row_dirty)

    def _collect(self) -> list[dict]:
        return [
            {key: entry.get().strip() for key, entry in entries.items()}
            for entries in self._row_entries
        ]

    def _validate_row(self, row_idx: int, row: dict) -> Optional[str]:
        return _validate_preset_row(row_idx, row)

    def _save(self):
        data = self._collect()
        errs: list[str] = []
        for i, row in enumerate(data):
            err = self._validate_row(i, row)
            if err:
                errs.append(err)
        if errs:
            Messagebox.show_error("\n".join(errs[:8]), "저장 불가")
            return

        try:
            preset.save_presets(data)
            self._unbind_mousewheel()
            Messagebox.show_info("프리셋이 저장되었습니다.", "저장 완료")
            self.top.destroy()
        except OSError as e:
            Messagebox.show_error(f"저장 실패:\n{e}", "오류")

    def _on_cancel(self):
        if self._has_unsaved_changes():
            ans = Messagebox.yesno(
                "변경된 내용이 있습니다. 저장하지 않고 닫을까요?",
                "확인",
            )
            if str(ans).strip().lower() not in ("yes", "예", "y"):
                return
        self._unbind_mousewheel()
        self.top.destroy()

    @staticmethod
    def _validate_ip(value: str, char: str) -> bool:
        return _validate_ip_key(value, char)


class SinglePresetDialog:
    def __init__(
        self,
        parent: ttk.Window,
        idx: int,
        current_adapter: Optional[str] = None,
        current_config: Optional[IPConfig] = None,
    ):
        self._parent = parent
        self._idx = idx
        self._current_adapter = current_adapter
        self._current_config = current_config
        self.saved = False

        self.top = ttk.Toplevel(parent)
        self.top.title(f"프리셋 {idx + 1} 편집")
        self.top.transient(parent)
        self.top.grab_set()
        self.top.resizable(False, False)

        self._entries: dict[str, ttk.Entry] = {}

        self._build_ui()
        self._load_slot()
        _center_toplevel(self.top, self._parent, max_h_ratio=0.85)

        self.top.protocol("WM_DELETE_WINDOW", self._cancel)
        self.top.bind("<Escape>", lambda _e: self._cancel())
        self.top.bind("<Return>", lambda _e: self._save())

    def _build_ui(self) -> None:
        vcmd = (self.top.register(_validate_ip_key), "%P", "%S")
        can_fill = bool(self._current_config and self._current_config.ip)

        body = ttk.Frame(self.top, padding=(16, 14, 16, 8))
        body.pack(fill=BOTH, expand=YES)

        tool_row = ttk.Frame(body)
        tool_row.pack(fill=X, pady=(0, 10))

        ttk.Label(
            tool_row,
            text=f"슬롯 {self._idx + 1}",
            style="Heading.TLabel",
        ).pack(side=LEFT)

        ttk.Button(
            tool_row,
            text="비우기",
            bootstyle=(SECONDARY, OUTLINE),
            command=self._clear_fields,
        ).pack(side=RIGHT, padx=(6, 0))

        ttk.Button(
            tool_row,
            text="현재값 채우기",
            bootstyle=(INFO, OUTLINE),
            command=self._fill_from_current,
            state=(NORMAL if can_fill else DISABLED),
        ).pack(side=RIGHT)

        form = ttk.Frame(body)
        form.pack(fill=X)
        form.columnconfigure(1, weight=1)

        for row_idx, (label_text, key) in enumerate(_LABELS):
            ttk.Label(
                form,
                text=label_text,
                width=_LBL_W,
                anchor="w",
                style="Body.TLabel",
            ).grid(row=row_idx, column=0, sticky="w", padx=(0, 8), pady=3)

            ent = _make_field_widget(form, key, vcmd)
            ent.configure(width=24)
            ent.grid(row=row_idx, column=1, sticky="ew", pady=3)
            if key == "ip_addr":
                ent.bind("<FocusOut>", lambda _e: self._on_ip_focus_out())
            self._entries[key] = ent

        btn_bar = ttk.Frame(self.top, padding=(16, 8, 16, 14))
        btn_bar.pack(fill=X)

        ttk.Button(
            btn_bar,
            text="저장",
            bootstyle=PRIMARY,
            width=10,
            command=self._save,
        ).pack(side=RIGHT, padx=(8, 0))

        ttk.Button(
            btn_bar,
            text="취소",
            bootstyle=(SECONDARY, OUTLINE),
            width=10,
            command=self._cancel,
        ).pack(side=RIGHT)

    def _load_slot(self) -> None:
        data = preset.load_presets()
        row = data[self._idx] if self._idx < len(data) else {}
        for key, entry in self._entries.items():
            entry.delete(0, END)
            entry.insert(0, row.get(key, ""))

    def _on_ip_focus_out(self) -> None:
        ip = self._entries["ip_addr"].get().strip()
        if network.is_valid_ip(ip) and not self._entries["subnet"].get().strip():
            self._entries["subnet"].insert(0, "255.255.255.0")

    def _fill_from_current(self) -> None:
        if not (self._current_config and self._current_config.ip):
            return
        cfg = self._current_config
        for key, value in (
            ("ip_addr", cfg.ip),
            ("subnet", cfg.subnet),
            ("gateway", cfg.gateway),
            ("dns", cfg.primary_dns),
        ):
            self._entries[key].delete(0, END)
            self._entries[key].insert(0, value)

    def _clear_fields(self) -> None:
        for entry in self._entries.values():
            entry.delete(0, END)

    def _save(self) -> None:
        row = {key: entry.get().strip() for key, entry in self._entries.items()}
        err = _validate_preset_row(self._idx, row)
        if err:
            Messagebox.show_error(err, "저장 불가")
            return

        try:
            data = preset.load_presets()
            if self._idx < len(data):
                data[self._idx] = row
                preset.save_presets(data)
            self.saved = True
            self.top.destroy()
        except OSError as e:
            Messagebox.show_error(f"저장 실패:\n{e}", "오류")

    def _cancel(self) -> None:
        self.saved = False
        self.top.destroy()
