from __future__ import annotations

import re
import tkinter as tk
from typing import Optional

import ttkbootstrap as ttk
from ttkbootstrap.constants import *
from ttkbootstrap.dialogs import Messagebox

import network
import preset
from ui import styles
from ui.tab_manual import ManualTab
from ui.tab_preset import PresetTab


_GEOMETRY_RE = re.compile(r"^(\d+)x(\d+)([+-]\d+)([+-]\d+)$")

CLOSE_ACTION_LABELS: dict[str, str] = {
    "ask":      "매번 묻기",
    "minimize": "트레이로 내리기",
    "exit":     "완전 종료",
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
            minsize=(380, 480),
        )

        self.manual_tab: Optional[ManualTab] = None
        self.preset_tab: Optional[PresetTab] = None
        self.tray = None

        network.warmup_session_async()

        styles.register_styles(ttk.Style())
        self._build_ui()
        self._restore_geometry()
        self._init_tray()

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

    def _build_ui(self):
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

        ttk.Separator(root).pack(fill=X, pady=10)

        nb = ttk.Notebook(root)
        nb.pack(fill=BOTH, expand=YES)

        manual_frame = ttk.Frame(nb)
        preset_frame = ttk.Frame(nb)
        nb.add(manual_frame, text="  수동 설정  ")
        nb.add(preset_frame, text="  프리셋  ")

        self.manual_tab = ManualTab(manual_frame)
        self.preset_tab = PresetTab(preset_frame, self.manual_tab)

        footer = ttk.Frame(root)
        footer.pack(fill=X, pady=(8, 0))
        ttk.Label(
            footer, text="made by daengsik  v2.3",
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

    def _on_theme_change(self, _event):
        theme = self.theme_cbo.get()
        style = ttk.Style()
        style.theme_use(theme)
        # 테마 전환 시 ttk 스타일 캐시가 초기화되므로 커스텀 스타일 재등록
        styles.register_styles(style)
        preset.save_config({**preset.load_config(), "theme": theme})
        try:
            if self.manual_tab and self.manual_tab.current_detail:
                self.manual_tab._apply_detail(self.manual_tab.current_detail)
            if self.preset_tab:
                self.preset_tab.reload()
        except Exception:
            pass

    def _init_tray(self) -> None:
        try:
            from tray import TrayController
            self.tray = TrayController(self)
            self.tray.start()
            if not self.tray.running:
                self.tray = None
            else:
                if self.preset_tab is not None:
                    self.preset_tab.set_on_change(self._refresh_tray_menu)
                if self.manual_tab is not None:
                    self.manual_tab.add_listener(lambda _d: self._refresh_tray_menu())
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
            if self.manual_tab:
                self.manual_tab.refresh()
        except Exception:
            pass

    def minimize_to_tray(self) -> None:
        self._save_geometry()
        try:
            self.window.withdraw()
        except Exception:
            pass

    def apply_preset_from_tray(self, idx: int) -> None:
        if self.manual_tab is None:
            return
        if not self.manual_tab.current_adapter:
            self.show_window()
            Messagebox.show_warning(
                "어댑터가 선택되지 않았습니다. 수동 설정 탭에서 어댑터를 먼저 선택하세요.",
                "트레이 프리셋",
            )
            return
        data = preset.load_presets()
        if idx >= len(data):
            return
        p = data[idx]
        if not p["ip_addr"]:
            return
        dns = [d for d in (p["dns"],) if d]
        self.manual_tab.apply_from_preset(
            p["ip_addr"], p["subnet"], p["gateway"], dns,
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
