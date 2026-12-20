from __future__ import annotations

from typing import TYPE_CHECKING, Optional

import ttkbootstrap as ttk
from ttkbootstrap.constants import *
from ttkbootstrap.dialogs import Messagebox

import network
from network import AdapterDetail

if TYPE_CHECKING:
    from app import IPChangerApp


class ManualTab:
    def __init__(self, parent: ttk.Frame, app: "IPChangerApp"):
        self.app = app
        self.window: ttk.Window = parent.winfo_toplevel()
        self._adapter_enabled = False
        self._can_undo = False
        self._busy = False

        self._build_ui(parent)

    def _build_ui(self, parent: ttk.Frame) -> None:
        frame = ttk.Frame(parent, padding=(10, 10))
        frame.pack(fill=BOTH, expand=YES)

        vcmd = (self.window.register(self._validate_ip), "%P", "%S")

        ip_lf = ttk.LabelFrame(frame, text="IP 설정")
        ip_lf.pack(fill=X, pady=(0, 8))

        ip_inner = ttk.Frame(ip_lf)
        ip_inner.pack(fill=X, padx=8, pady=6)
        self.ip_entry = self._make_entry(ip_inner, "IP 주소", vcmd)
        self.subnet_entry = self._make_subnet_combo(ip_inner, "서브넷 마스크", vcmd)
        self.gateway_entry = self._make_entry(ip_inner, "기본 게이트웨이", vcmd)

        dns_lf = ttk.LabelFrame(frame, text="DNS 설정")
        dns_lf.pack(fill=X, pady=(0, 8))

        dns_inner = ttk.Frame(dns_lf)
        dns_inner.pack(fill=X, padx=8, pady=6)
        self.dns_entry = self._make_entry(dns_inner, "기본 DNS", vcmd)
        self.dns2_entry = self._make_entry(dns_inner, "보조 DNS", vcmd)

        btn_frame = ttk.Frame(frame)
        btn_frame.pack(fill=X, pady=(4, 0))

        self.apply_btn = ttk.Button(
            btn_frame,
            text="적용",
            bootstyle=PRIMARY,
            width=10,
            command=self._on_apply,
            state=DISABLED,
        )
        self.apply_btn.pack(side=RIGHT, padx=(8, 0))

        self.dhcp_btn = ttk.Button(
            btn_frame,
            text="DHCP",
            bootstyle=(SUCCESS, OUTLINE),
            width=10,
            command=self.app.apply_dhcp,
            state=DISABLED,
        )
        self.dhcp_btn.pack(side=RIGHT)

        self.undo_btn = ttk.Button(
            btn_frame,
            text="되돌리기",
            bootstyle=(WARNING, OUTLINE),
            width=10,
            command=self.app.undo_last,
            state=DISABLED,
        )
        self.undo_btn.pack(side=LEFT)

        self._all_entries = [
            self.ip_entry,
            self.subnet_entry,
            self.gateway_entry,
            self.dns_entry,
            self.dns2_entry,
        ]

        self.ip_entry.bind("<FocusOut>", self._on_ip_focus_out)
        for widget in self._all_entries:
            widget.bind("<Return>", lambda _e: self._on_apply())

    @staticmethod
    def _make_entry(parent: ttk.Frame, label_text: str, vcmd) -> ttk.Entry:
        row = ttk.Frame(parent)
        row.pack(fill=X, pady=3)
        ttk.Label(row, text=label_text, width=14, style="Body.TLabel").pack(side=LEFT)
        entry = ttk.Entry(
            row,
            validate="key",
            validatecommand=vcmd,
            justify="center",
            state=DISABLED,
        )
        entry.pack(side=RIGHT, fill=X, expand=YES)
        return entry

    @staticmethod
    def _make_subnet_combo(parent: ttk.Frame, label_text: str, vcmd) -> ttk.Combobox:
        row = ttk.Frame(parent)
        row.pack(fill=X, pady=3)
        ttk.Label(row, text=label_text, width=14, style="Body.TLabel").pack(side=LEFT)
        combo = ttk.Combobox(
            row,
            values=network.COMMON_SUBNETS,
            validate="key",
            validatecommand=vcmd,
            justify="center",
            state=DISABLED,
        )
        combo.pack(side=RIGHT, fill=X, expand=YES)
        return combo

    def _on_ip_focus_out(self, _event) -> None:
        if self._busy or not self._adapter_enabled:
            return
        ip = self.ip_entry.get().strip()
        if network.is_valid_ip(ip) and not self.subnet_entry.get().strip():
            self.subnet_entry.insert(0, "255.255.255.0")

    def load_detail(self, detail: Optional[AdapterDetail], can_undo: bool) -> None:
        self._can_undo = can_undo
        is_enabled = bool(
            detail is not None
            and detail.info.status.strip().lower() != "disabled"
            and detail.config is not None
        )
        self._adapter_enabled = is_enabled

        for e in self._all_entries:
            e.configure(state="normal")
            e.delete(0, END)

        if is_enabled and detail and detail.config:
            cfg = detail.config
            self.ip_entry.insert(0, cfg.ip)
            self.subnet_entry.insert(0, cfg.subnet)
            self.gateway_entry.insert(0, cfg.gateway)
            self.dns_entry.insert(0, cfg.primary_dns)
            self.dns2_entry.insert(0, cfg.secondary_dns)

        self._sync_widget_states()

    def set_busy(self, busy: bool) -> None:
        self._busy = busy
        self._sync_widget_states()

    def _sync_widget_states(self) -> None:
        entry_state = "normal" if (not self._busy and self._adapter_enabled) else DISABLED
        for e in self._all_entries:
            e.configure(state=entry_state)

        has_adapter = bool(self.app.current_adapter)
        self.apply_btn.configure(
            state=(NORMAL if (not self._busy and has_adapter and self._adapter_enabled) else DISABLED),
        )
        self.dhcp_btn.configure(
            state=(NORMAL if (not self._busy and has_adapter) else DISABLED),
        )
        self.undo_btn.configure(
            state=(NORMAL if (not self._busy and has_adapter and self._can_undo) else DISABLED),
        )

    def _collect_input(self) -> Optional[dict]:
        ip = self.ip_entry.get().strip()
        subnet = self.subnet_entry.get().strip()
        gateway = self.gateway_entry.get().strip()
        dns1 = self.dns_entry.get().strip()
        dns2 = self.dns2_entry.get().strip()
        dns_list = [d for d in (dns1, dns2) if d]

        err, warn = network.validate_ipv4_config(ip, subnet, gateway, dns_list)
        if err:
            Messagebox.show_warning(err, "입력 오류")
            return None
        if warn:
            ans = Messagebox.yesno(warn, "경고")
            if str(ans).strip().lower() not in ("yes", "예", "y"):
                return None

        return {
            "ip": ip,
            "subnet": subnet,
            "gateway": gateway,
            "dns": dns_list,
        }

    def _on_apply(self) -> None:
        if self._busy:
            return
        if not self.app.current_adapter:
            Messagebox.show_warning("어댑터를 선택하세요.", "경고")
            return
        if not self._adapter_enabled:
            Messagebox.show_warning(
                "비활성화된 어댑터입니다. 상단에서 어댑터를 먼저 활성화하세요.",
                "경고",
            )
            return
        data = self._collect_input()
        if not data:
            return
        self.app.apply_static(
            data["ip"],
            data["subnet"],
            data["gateway"],
            data["dns"],
            action="static",
        )

    @staticmethod
    def _validate_ip(value: str, _char: str) -> bool:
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
