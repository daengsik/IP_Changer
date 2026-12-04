from __future__ import annotations

from typing import Literal, Optional

import ttkbootstrap as ttk
from ttkbootstrap.constants import *


CloseAction = Literal["minimize", "exit"]


class CloseConfirmDialog:
    def __init__(self, parent: ttk.Window):
        self.top = ttk.Toplevel(parent)
        self.top.title("프로그램 종료")
        self.top.transient(parent)
        self.top.grab_set()
        self.top.resizable(False, False)

        self.result: Optional[CloseAction] = None
        self.remember = False

        self._remember_var = ttk.BooleanVar(value=False)

        self._build_ui()
        self._autosize_and_center(parent)

        self.top.protocol("WM_DELETE_WINDOW", self._on_cancel)
        self.top.bind("<Escape>", lambda _e: self._on_cancel())

    def _build_ui(self):
        body = ttk.Frame(self.top, padding=(24, 20, 24, 8))
        body.pack(fill=BOTH, expand=YES)

        ttk.Label(
            body,
            text="프로그램 종료",
            style="Heading.TLabel",
        ).pack(anchor="w")

        ttk.Checkbutton(
            body,
            text="다시 묻지 않기",
            variable=self._remember_var,
        ).pack(anchor="w", pady=(14, 0))

        btn_bar = ttk.Frame(self.top, padding=(24, 12, 24, 18))
        btn_bar.pack(fill=X)

        ttk.Button(
            btn_bar, text="완전 종료",
            bootstyle=(DANGER, OUTLINE), width=10,
            command=lambda: self._choose("exit"),
        ).pack(side=RIGHT, padx=(8, 0))

        ttk.Button(
            btn_bar, text="트레이",
            bootstyle=PRIMARY, width=10,
            command=lambda: self._choose("minimize"),
        ).pack(side=RIGHT)

    def _autosize_and_center(self, parent: ttk.Window):
        self.top.update_idletasks()
        w = self.top.winfo_reqwidth()
        h = self.top.winfo_reqheight()
        try:
            px = parent.winfo_rootx()
            py = parent.winfo_rooty()
            pw = parent.winfo_width()
            ph = parent.winfo_height()
            x = px + max(0, (pw - w) // 2)
            y = py + max(0, (ph - h) // 2)
        except Exception:
            sw = self.top.winfo_screenwidth()
            sh = self.top.winfo_screenheight()
            x = max(0, (sw - w) // 2)
            y = max(0, (sh - h) // 2)
        self.top.geometry(f"{w}x{h}+{x}+{y}")

    def _choose(self, action: CloseAction):
        self.result = action
        self.remember = bool(self._remember_var.get())
        self.top.destroy()

    def _on_cancel(self):
        self.result = None
        self.remember = False
        self.top.destroy()
