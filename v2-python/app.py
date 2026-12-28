from __future__ import annotations

import os
import re
import threading
import tkinter as tk
from typing import Optional

import ttkbootstrap as ttk
from ttkbootstrap.constants import *
from ttkbootstrap.dialogs import Messagebox

import errors
import network
import preset
from network import AdapterDetail, IPConfig
from ui import styles
from ui.dialog_error import show_error_dialog
from ui.tab_manual import ManualTab
from ui.tab_preset import PresetTab


_GEOMETRY_RE = re.compile(r"^(\d+)x(\d+)([+-]\d+)([+-]\d+)$")

CLOSE_ACTION_LABELS: dict[str, str] = {
    "ask":      "매번 묻기",
    "minimize": "트레이로 내리기",
    "exit":     "완전 종료",
}

_STATUS_STYLES: dict[str, str] = {
    "info": "StatusInfo.TLabel",
    "success": "StatusSuccess.TLabel",
    "warning": "StatusWarning.TLabel",
    "danger": "StatusDanger.TLabel",
}

_FALLBACK_THEME = "litera"


def _valid_themes() -> set[str]:
    try:
        from ttkbootstrap.themes.standard import STANDARD_THEMES
        return set(STANDARD_THEMES.keys())
    except Exception:
        return set()


def _resolve_theme(requested: str) -> str:
    valid = _valid_themes()
    if valid:
        return requested if requested in valid else _FALLBACK_THEME
    return requested


class IPChangerApp:
    def __init__(self):
        preset.init_presets()

        cfg = preset.load_config()
        requested = cfg.get("theme", _FALLBACK_THEME)
        applied = _resolve_theme(requested)
        if applied != requested:
            preset.save_config({**cfg, "theme": applied})

        self.window = ttk.Window(
            title="IP Changer",
            themename=applied,
            resizable=(True, True),
            minsize=(420, 540),
        )

        self.current_adapter: Optional[str] = None
        self.current_detail: Optional[AdapterDetail] = None
        self._adapters: list[network.AdapterInfo] = []
        self._busy: bool = False
        self._load_seq: int = 0
        self._fetch_seq: int = 0
        self._dhcp_check_seq: int = 0
        self._status_level: str = "info"

        self.manual_tab: Optional[ManualTab] = None
        self.preset_tab: Optional[PresetTab] = None
        self.tray = None

        network.warmup_session_async()

        styles.register_styles(ttk.Style())
        self._build_ui()
        self._restore_geometry()
        self._init_tray()
        self.load_adapters()

        self.window.protocol("WM_DELETE_WINDOW", self._on_close_request)

    def _restore_geometry(self) -> None:
        cfg = preset.load_config()
        saved = cfg.get("window_geometry")
        if isinstance(saved, str) and self._geometry_fits_screen(saved):
            self.window.geometry(saved)
            return
        self._autosize_and_center()

    def _autosize_and_center(self) -> None:
        win = self.window
        win.update_idletasks()
        win.geometry("")
        win.update_idletasks()
        w = win.winfo_reqwidth()
        h = win.winfo_reqheight()
        screen_w = win.winfo_screenwidth()
        screen_h = win.winfo_screenheight()
        w = min(w, int(screen_w * 0.9))
        h = min(h, int(screen_h * 0.9))
        x = max(0, (screen_w - w) // 2)
        y = max(0, (screen_h - h) // 2)
        win.geometry(f"{w}x{h}+{x}+{y}")

    def _geometry_fits_screen(self, geom: str) -> bool:
        m = _GEOMETRY_RE.match(geom.strip())
        if not m:
            return False
        try:
            w, h, x, y = int(m[1]), int(m[2]), int(m[3]), int(m[4])
        except ValueError:
            return False
        if w < 200 or h < 200:
            return False
        sw = self.window.winfo_screenwidth()
        sh = self.window.winfo_screenheight()
        if x + w < 50 or y + h < 50:
            return False
        if x > sw - 50 or y > sh - 50:
            return False
        if w > sw or h > sh:
            return False
        return True

    def _save_geometry(self) -> None:
        try:
            geom = self.window.geometry()
        except Exception:
            return
        if not _GEOMETRY_RE.match(geom.strip()):
            return
        try:
            preset.save_config({**preset.load_config(), "window_geometry": geom})
        except OSError:
            pass

    def _build_ui(self) -> None:
        root = ttk.Frame(self.window, padding=(12, 12))
        root.pack(fill=BOTH, expand=YES)

        header = ttk.Frame(root)
        header.pack(fill=X)

        ttk.Label(header, text="IP Changer", style="Title.TLabel").pack(side=LEFT)

        theme_box = ttk.Frame(header)
        theme_box.pack(side=RIGHT)

        style = ttk.Style()
        theme_names = style.theme_names()
        self.theme_cbo = ttk.Combobox(
            theme_box, values=theme_names, state="readonly", width=14,
        )
        self.theme_cbo.current(theme_names.index(style.theme.name))
        self.theme_cbo.pack(side=LEFT)
        self.theme_cbo.bind("<<ComboboxSelected>>", self._on_theme_change)

        self._build_settings_menu(theme_box)

        ttk.Separator(root).pack(fill=X, pady=8)

        adpt_lf = ttk.LabelFrame(root, text="네트워크 어댑터")
        adpt_lf.pack(fill=X, pady=(0, 8))

        top_row = ttk.Frame(adpt_lf)
        top_row.pack(fill=X, padx=8, pady=(6, 4))

        self.adpt_cbo = ttk.Combobox(top_row, state="readonly")
        self.adpt_cbo.pack(side=LEFT, fill=X, expand=YES)
        self.adpt_cbo.bind("<<ComboboxSelected>>", self._on_adapter_selected)

        self.refresh_btn = ttk.Button(
            top_row,
            text="새로고침",
            bootstyle=(SECONDARY, OUTLINE),
            width=8,
            command=self.load_adapters,
        )
        self.refresh_btn.pack(side=RIGHT, padx=(8, 0))

        state_row = ttk.Frame(adpt_lf)
        state_row.pack(fill=X, padx=8, pady=(0, 6))

        self.toggle_var = ttk.BooleanVar(value=False)
        self.toggle_btn = ttk.Checkbutton(
            state_row,
            text="어댑터 활성화",
            variable=self.toggle_var,
            bootstyle=(SUCCESS, ROUND, TOGGLE),
            command=self._on_toggle,
            state=DISABLED,
        )
        self.toggle_btn.pack(side=LEFT)

        self.adapter_state_lbl = ttk.Label(
            state_row,
            text="",
            style="BadgeSecondary.TLabel",
        )
        self.adapter_state_lbl.pack(side=RIGHT)

        nb = ttk.Notebook(root)
        nb.pack(fill=BOTH, expand=YES)

        manual_frame = ttk.Frame(nb)
        preset_frame = ttk.Frame(nb)
        nb.add(manual_frame, text="  수동 설정  ")
        nb.add(preset_frame, text="  프리셋  ")

        self.manual_tab = ManualTab(manual_frame, self)
        self.preset_tab = PresetTab(preset_frame, self)

        status_bar = ttk.Frame(root)
        status_bar.pack(fill=X, pady=(8, 0))

        self.status_lbl = ttk.Label(
            status_bar,
            text="",
            style="StatusInfo.TLabel",
            anchor="w",
        )
        self.status_lbl.pack(side=LEFT, fill=X, expand=YES)

        self.busy_bar = ttk.Progressbar(
            status_bar,
            mode="indeterminate",
            length=80,
            bootstyle=PRIMARY,
        )

        footer = ttk.Frame(root)
        footer.pack(fill=X, pady=(6, 0))
        ttk.Label(
            footer,
            text="made by daengsik  v2.3",
            style="Footer.TLabel",
            bootstyle=SECONDARY,
        ).pack(side=LEFT)

    def _build_settings_menu(self, parent: ttk.Frame) -> None:
        # ttk.Menubutton은 LINK 합성 스타일을 거부하므로 OUTLINE 사용
        btn = ttk.Menubutton(parent, text="⚙", bootstyle=(SECONDARY, OUTLINE), width=3)
        btn.pack(side=LEFT, padx=(6, 0))

        menu = tk.Menu(btn, tearoff=False)
        btn["menu"] = menu

        current = preset.load_config().get("close_action") or "ask"
        self._close_action_var = tk.StringVar(value=current)

        close_menu = tk.Menu(menu, tearoff=False)
        for value, label in CLOSE_ACTION_LABELS.items():
            close_menu.add_radiobutton(
                label=label,
                value=value,
                variable=self._close_action_var,
                command=lambda v=value: self._set_close_action(v),
            )
        menu.add_cascade(label="X 버튼 동작", menu=close_menu)
        menu.add_separator()
        menu.add_command(label="로그 폴더 열기", command=self._open_log_folder)

    def _open_log_folder(self) -> None:
        folder = errors.get_log_dir()
        try:
            os.startfile(str(folder))
        except (AttributeError, OSError):
            Messagebox.show_info(str(folder), "로그 경로")

    def _set_close_action(self, value: str) -> None:
        if value not in CLOSE_ACTION_LABELS:
            return
        cfg = preset.load_config()
        if value == "ask":
            cfg.pop("close_action", None)
            preset.save_config(cfg)
        else:
            preset.save_config({**cfg, "close_action": value})
        try:
            self._close_action_var.set(value)
        except Exception:
            pass
        if self.tray is not None:
            self.tray.refresh_menu()

    def get_close_action(self) -> str:
        return preset.load_config().get("close_action") or "ask"

    def get_current_config(self) -> Optional[IPConfig]:
        if self.current_detail and self.current_detail.config:
            return self.current_detail.config
        return None

    def set_status(self, text: str, level: str = "info") -> None:
        resolved = level if level in _STATUS_STYLES else "info"
        self._status_level = resolved
        self.status_lbl.configure(text=text, style=_STATUS_STYLES[resolved])

    def set_busy(self, busy: bool, message: str = "", level: str = "info") -> None:
        self._busy = busy
        self.adpt_cbo.configure(state=(DISABLED if busy else "readonly"))
        self.refresh_btn.configure(state=(DISABLED if busy else NORMAL))
        self.toggle_btn.configure(
            state=(DISABLED if (busy or not self.current_adapter) else NORMAL),
        )
        if self.manual_tab is not None:
            self.manual_tab.set_busy(busy)
        if self.preset_tab is not None:
            self.preset_tab.set_busy(busy)

        if busy:
            if not self.busy_bar.winfo_ismapped():
                self.busy_bar.pack(side=RIGHT, padx=(8, 0))
            self.busy_bar.start(12)
        else:
            self.busy_bar.stop()
            self.busy_bar.pack_forget()

        if message:
            self.set_status(message, level)

    def _update_adapter_badge(self, detail: Optional[AdapterDetail]) -> None:
        if detail is None:
            self.adapter_state_lbl.configure(text="", style="BadgeSecondary.TLabel")
            return
        info = detail.info
        cfg = detail.config
        badge_style = styles.status_badge_style(info.status)
        if info.status.strip().lower() == "disabled" or cfg is None:
            text = info.status_label
        else:
            mode = "DHCP" if cfg.is_dhcp else "정적 IP"
            parts = [info.status_label, mode]
            if cfg.is_apipa:
                parts.append("APIPA")
            text = " · ".join(parts)
        self.adapter_state_lbl.configure(text=text, style=badge_style)

    def _post(self, fn) -> None:
        try:
            self.window.after(0, fn)
        except Exception:
            pass

    def load_adapters(self) -> None:
        if self._busy:
            return
        self._load_seq += 1
        seq = self._load_seq
        self.set_status("어댑터 목록 불러오는 중...", "info")

        def worker():
            try:
                adapters = network.get_adapters()
            except Exception as exc:
                self._post(lambda msg=str(exc): self._on_adapters_error(seq, msg))
                return
            self._post(lambda: self._on_adapters_loaded(seq, adapters))

        threading.Thread(target=worker, daemon=True).start()

    def _on_adapters_error(self, seq: int, msg: str) -> None:
        if seq != self._load_seq or self._busy:
            return
        self.set_status("어댑터 목록 조회 실패", "danger")
        show_error_dialog(self.window, "어댑터 목록 조회", msg)

    def _on_adapters_loaded(self, seq: int, adapters: list[network.AdapterInfo]) -> None:
        if seq != self._load_seq or self._busy:
            return
        self._adapters = adapters
        labels = [a.combo_label for a in adapters]
        self.adpt_cbo.configure(values=labels)

        if adapters:
            target_idx = 0
            if self.current_adapter:
                for i, a in enumerate(adapters):
                    if a.name == self.current_adapter:
                        target_idx = i
                        break
            self.adpt_cbo.current(target_idx)
            self.current_adapter = adapters[target_idx].name
            self.refresh_adapter()
        else:
            self._fetch_seq += 1
            self.current_adapter = None
            self.current_detail = None
            self.adpt_cbo.set("")
            self.toggle_var.set(False)
            self.toggle_btn.configure(state=DISABLED)
            self._update_adapter_badge(None)
            if self.manual_tab is not None:
                self.manual_tab.load_detail(None, False)
            if self.preset_tab is not None:
                self.preset_tab.on_adapter_detail(None)
            self.set_status("네트워크 어댑터를 찾을 수 없습니다.", "warning")
            self._refresh_tray_menu()

    def _on_adapter_selected(self, _event) -> None:
        if self._busy:
            return
        idx = self.adpt_cbo.current()
        if idx < 0 or idx >= len(self._adapters):
            return
        self.current_adapter = self._adapters[idx].name
        self._dhcp_check_seq += 1
        self.refresh_adapter()

    def refresh_adapter(
        self,
        check_dhcp: bool = False,
        dhcp_seq: int = 0,
        preserve_status: bool = False,
    ) -> None:
        if dhcp_seq and (dhcp_seq != self._dhcp_check_seq or self._busy):
            return
        if not self.current_adapter:
            return
        adapter = self.current_adapter
        self._fetch_seq += 1
        seq = self._fetch_seq
        if not check_dhcp and not preserve_status and not self._busy:
            self.set_status("정보 불러오는 중...", "info")

        def worker():
            try:
                detail = network.get_adapter_detail(adapter)
            except Exception as exc:
                self._post(lambda msg=str(exc): self._on_refresh_error(seq, adapter, msg))
                return
            self._post(
                lambda: self._on_detail_loaded(seq, detail, check_dhcp, dhcp_seq, preserve_status),
            )

        threading.Thread(target=worker, daemon=True).start()

    def _on_refresh_error(self, seq: int, adapter: str, msg: str) -> None:
        if seq != self._fetch_seq:
            return
        self.set_status("어댑터 정보 조회 실패", "danger")
        show_error_dialog(self.window, "어댑터 정보 조회", msg, {"어댑터": adapter})

    def _on_detail_loaded(
        self,
        seq: int,
        detail: AdapterDetail,
        check_dhcp: bool,
        dhcp_seq: int,
        preserve_status: bool,
    ) -> None:
        if seq != self._fetch_seq:
            return
        if not self.current_adapter or detail.info.name != self.current_adapter:
            return

        self.current_detail = detail
        info = detail.info
        cfg = detail.config

        for i, item in enumerate(self._adapters):
            if item.name == info.name:
                self._adapters[i] = info
                self.adpt_cbo.configure(values=[a.combo_label for a in self._adapters])
                self.adpt_cbo.current(i)
                break

        is_enabled = info.status.strip().lower() != "disabled"
        self.toggle_var.set(is_enabled)
        self.toggle_btn.configure(state=(DISABLED if self._busy else NORMAL))
        self._update_adapter_badge(detail)

        history = preset.load_history()
        can_undo = any(
            e.get("adapter") == info.name and e.get("before") is not None
            for e in history
        )
        if self.manual_tab is not None:
            self.manual_tab.load_detail(detail, can_undo)
        if self.preset_tab is not None:
            self.preset_tab.on_adapter_detail(detail)

        self._refresh_tray_menu()

        if check_dhcp and dhcp_seq == self._dhcp_check_seq and is_enabled:
            if cfg is None or cfg.is_apipa or not cfg.ip:
                self.set_status(
                    "DHCP 서버 응답 없음 — 케이블 연결 또는 공유기 상태를 확인하세요.",
                    "warning",
                )
            else:
                self.set_status(f"DHCP IP 할당 완료 ({cfg.ip})", "success")
            return

        if not preserve_status and not self._busy:
            if not is_enabled:
                self.set_status("어댑터가 비활성화되어 있습니다.", "warning")
            elif cfg and cfg.is_apipa:
                self.set_status("APIPA 주소 할당됨 — 외부 통신 불가", "warning")
            elif cfg and cfg.ip:
                self.set_status(f"{info.name} · {cfg.ip}", "info")
            else:
                self.set_status(f"{info.name} · IP 미할당", "info")

    def apply_static(
        self,
        ip: str,
        subnet: str,
        gateway: str,
        dns_list: list[str],
        action: str = "static",
        preset_name: str = "",
    ) -> None:
        if self._busy:
            return
        if not self.current_adapter:
            Messagebox.show_warning("어댑터를 선택하세요.", "경고")
            return

        adapter = self.current_adapter
        before = self.get_current_config()
        self._dhcp_check_seq += 1
        op_label = (
            f"프리셋 적용 ({preset_name})"
            if action == "preset" and preset_name
            else ("프리셋 적용" if action == "preset" else "IP 적용")
        )
        self.set_busy(True, f"{op_label} 중...", "info")

        def worker():
            ok = False
            msg = ""
            cancelled = False
            try:
                if before is None or before.ip != ip:
                    # 로컬 다른 인터페이스 소유 IP는 ping이 자기 자신에 응답하므로 원격 충돌 경고를 생략
                    local_conflicts = network.find_local_ip_conflicts(ip, adapter)
                    if not local_conflicts and network.is_ip_in_use(ip, timeout_ms=400):
                        proceed = {"v": False}
                        done = threading.Event()

                        def ask():
                            try:
                                ans = Messagebox.yesno(
                                    f"{ip} 가 이미 네트워크에서 응답합니다.\n"
                                    "그래도 적용하시겠습니까?",
                                    "IP 충돌 경고",
                                )
                                proceed["v"] = str(ans).strip().lower() in ("yes", "예", "y")
                            finally:
                                done.set()

                        self._post(ask)
                        done.wait(timeout=60)
                        if not proceed["v"]:
                            cancelled = True
                            return

                ok, msg = network.apply_static_ipv4(adapter, ip, subnet, gateway, dns_list)
                if ok:
                    entry = {
                        "action": action,
                        "adapter": adapter,
                        "before": network.ipconfig_to_dict(before),
                        "after": {
                            "ip": ip,
                            "subnet": subnet,
                            "gateway": gateway,
                            "dns": list(dns_list),
                            "is_dhcp": False,
                        },
                    }
                    if preset_name:
                        entry["preset_name"] = preset_name
                    preset.append_history(entry)
            except Exception as exc:
                ok = False
                msg = str(exc)
            finally:
                def finish():
                    self.set_busy(False)
                    if cancelled:
                        self.set_status("취소되었습니다.", "info")
                        return
                    if ok:
                        done_label = f"{preset_name} 적용됨" if preset_name else "IP 설정이 적용되었습니다."
                        status_text = f"{done_label} ({msg})" if msg else done_label
                        self.set_status(status_text, "success")
                        self.window.after(150, lambda: self.refresh_adapter(preserve_status=True))
                    else:
                        self.set_status(f"{op_label} 실패", "danger")
                        show_error_dialog(
                            self.window,
                            op_label,
                            msg,
                            {
                                "어댑터": adapter,
                                "IP": ip,
                                "서브넷": subnet,
                                "게이트웨이": gateway,
                                "DNS": ", ".join(dns_list),
                            },
                        )

                self._post(finish)

        threading.Thread(target=worker, daemon=True).start()

    def apply_dhcp(self) -> None:
        if self._busy:
            return
        if not self.current_adapter:
            Messagebox.show_warning("어댑터를 선택하세요.", "경고")
            return

        adapter = self.current_adapter
        before = self.get_current_config()
        self._dhcp_check_seq += 1
        dhcp_seq = self._dhcp_check_seq
        self.set_busy(True, "DHCP 설정 중...", "info")

        def worker():
            ok = False
            msg = ""
            try:
                ok, msg = network.apply_dhcp(adapter)
                if ok:
                    preset.append_history({
                        "action": "dhcp",
                        "adapter": adapter,
                        "before": network.ipconfig_to_dict(before),
                        "after": {"is_dhcp": True},
                    })
            except Exception as exc:
                ok = False
                msg = str(exc)
            finally:
                def finish():
                    self.set_busy(False)
                    if ok:
                        self.set_status("DHCP가 적용되었습니다. (IP 협상 대기 중...)", "info")
                        # 어댑터 재시작 직후 DHCP 응답 지연을 고려해 2단계로 재조회
                        self.window.after(
                            1200,
                            lambda s=dhcp_seq: self.refresh_adapter(dhcp_seq=s, preserve_status=True),
                        )
                        self.window.after(
                            3000,
                            lambda s=dhcp_seq: self.refresh_adapter(check_dhcp=True, dhcp_seq=s),
                        )
                    else:
                        self.set_status("DHCP 설정 실패", "danger")
                        show_error_dialog(self.window, "DHCP 설정", msg, {"어댑터": adapter})

                self._post(finish)

        threading.Thread(target=worker, daemon=True).start()

    def undo_last(self) -> None:
        if self._busy:
            return
        if not self.current_adapter:
            return

        adapter = self.current_adapter
        entry = preset.pop_last_undoable(adapter)
        if not entry:
            Messagebox.show_info("되돌릴 변경 이력이 없습니다.", "안내")
            return
        before = network.ipconfig_from_dict(entry.get("before"))
        if not before:
            Messagebox.show_warning(
                "이전 설정 정보가 손상되어 되돌릴 수 없습니다.",
                "되돌리기 실패",
            )
            return

        self._dhcp_check_seq += 1
        dhcp_seq = self._dhcp_check_seq
        self.set_busy(True, "이전 설정으로 되돌리는 중...", "info")

        def worker():
            ok = False
            msg = ""
            try:
                if before.is_dhcp:
                    ok, msg = network.apply_dhcp(adapter)
                else:
                    ok, msg = network.apply_static_ipv4(
                        adapter,
                        before.ip,
                        before.subnet,
                        before.gateway,
                        list(before.dns),
                    )
            except Exception as exc:
                ok = False
                msg = str(exc)
            finally:
                def finish():
                    self.set_busy(False)
                    if ok:
                        status_text = f"이전 설정으로 복원됨 ({msg})" if msg else "이전 설정으로 복원됨"
                        self.set_status(status_text, "success")
                        if before.is_dhcp:
                            self.window.after(
                                1200,
                                lambda s=dhcp_seq: self.refresh_adapter(dhcp_seq=s, preserve_status=True),
                            )
                            self.window.after(
                                3000,
                                lambda s=dhcp_seq: self.refresh_adapter(check_dhcp=True, dhcp_seq=s),
                            )
                        else:
                            self.window.after(150, lambda: self.refresh_adapter(preserve_status=True))
                    else:
                        self.set_status("되돌리기 실패", "danger")
                        show_error_dialog(
                            self.window,
                            "이전 설정 복원",
                            msg,
                            {
                                "어댑터": adapter,
                                "복원 대상": "DHCP" if before.is_dhcp else before.ip,
                            },
                        )

                self._post(finish)

        threading.Thread(target=worker, daemon=True).start()

    def _on_toggle(self) -> None:
        if self._busy or not self.current_adapter:
            return
        adapter = self.current_adapter
        want_enable = bool(self.toggle_var.get())
        action = "어댑터 활성화" if want_enable else "어댑터 비활성화"
        self._dhcp_check_seq += 1
        self.set_busy(True, f"{action} 중...", "info")

        def worker():
            ok = False
            msg = ""
            try:
                if want_enable:
                    ok, msg = network.enable_adapter(adapter)
                else:
                    ok, msg = network.disable_adapter(adapter)
            except Exception as exc:
                ok = False
                msg = str(exc)
            finally:
                def finish():
                    self.set_busy(False)
                    if ok:
                        self.set_status(f"{action}됨", "success")
                        self.window.after(150, lambda: self.refresh_adapter(preserve_status=True))
                    else:
                        self.toggle_var.set(not want_enable)
                        self.set_status(f"{action} 실패", "danger")
                        show_error_dialog(self.window, action, msg, {"어댑터": adapter})

                self._post(finish)

        threading.Thread(target=worker, daemon=True).start()

    def _on_theme_change(self, _event) -> None:
        theme = self.theme_cbo.get()
        style = ttk.Style()
        style.theme_use(theme)
        # 테마 전환 시 ttk 스타일 캐시가 초기화되므로 커스텀 스타일 재등록
        styles.register_styles(style)
        preset.save_config({**preset.load_config(), "theme": theme})
        self._refresh_theme_styles()

    def _refresh_theme_styles(self) -> None:
        try:
            self._update_adapter_badge(self.current_detail)
            self.status_lbl.configure(style=_STATUS_STYLES[self._status_level])
            if self.preset_tab is not None:
                self.preset_tab.refresh_styles()
        except Exception:
            pass

    def _init_tray(self) -> None:
        try:
            from tray import TrayController
            self.tray = TrayController(self)
            self.tray.start()
            if not self.tray.running:
                self.tray = None
            elif self.preset_tab is not None:
                self.preset_tab.set_on_change(self._refresh_tray_menu)
        except Exception:
            self.tray = None

    def _refresh_tray_menu(self) -> None:
        if self.tray is not None:
            self.tray.refresh_menu()

    def _tray_available(self) -> bool:
        return self.tray is not None and self.tray.running

    def show_window(self) -> None:
        try:
            self.window.deiconify()
            self.window.state("normal")
            self.window.lift()
            self.window.focus_force()
            if not self._busy:
                self.refresh_adapter()
        except Exception:
            pass

    def minimize_to_tray(self) -> None:
        self._save_geometry()
        try:
            self.window.withdraw()
        except Exception:
            pass

    def apply_preset_from_tray(self, idx: int) -> None:
        if self._busy:
            return
        if not self.current_adapter:
            self.show_window()
            Messagebox.show_warning(
                "어댑터가 선택되지 않았습니다. 상단에서 어댑터를 먼저 선택하세요.",
                "트레이 프리셋",
            )
            return
        data = preset.load_presets()
        if idx >= len(data):
            return
        p = data[idx]
        if not p["ip_addr"]:
            return
        dns = [p["dns"]] if p["dns"] else []
        err, _warn = network.validate_ipv4_config(p["ip_addr"], p["subnet"], p["gateway"], dns)
        if err:
            self.show_window()
            Messagebox.show_warning(err, "프리셋 오류")
            return
        self.apply_static(
            p["ip_addr"],
            p["subnet"],
            p["gateway"],
            dns,
            action="preset",
            preset_name=p["name"] or f"프리셋 {idx + 1}",
        )

    def _on_close_request(self) -> None:
        if not self._tray_available():
            self.quit_app()
            return

        pref = self.get_close_action()
        if pref == "minimize":
            self.minimize_to_tray()
            return
        if pref == "exit":
            self.quit_app()
            return

        from ui.dialog_close import CloseConfirmDialog
        dlg = CloseConfirmDialog(self.window)
        self.window.wait_window(dlg.top)
        if dlg.result is None:
            return
        if dlg.remember:
            self._set_close_action(dlg.result)
        if dlg.result == "minimize":
            self.minimize_to_tray()
        else:
            self.quit_app()

    def quit_app(self) -> None:
        try:
            if self.window.state() != "withdrawn":
                self._save_geometry()
        except Exception:
            pass

        if self.tray is not None:
            try:
                self.tray.stop()
            except Exception:
                pass
            self.tray = None

        network.close_session()
        try:
            self.window.destroy()
        except Exception:
            pass

    def run(self):
        self.window.mainloop()
