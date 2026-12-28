from __future__ import annotations

import tkinter as tk
from typing import Optional

import ttkbootstrap as ttk
from ttkbootstrap.constants import *

import errors
from errors import ErrorReport


class ErrorDetailDialog:
    def __init__(self, parent: ttk.Window, report: ErrorReport):
        self._parent = parent
        self._report = report
        self._expanded = False
        self._copy_after_id: Optional[str] = None
        self._parent_visible = self._is_parent_visible(parent)

        self.top = ttk.Toplevel(parent)
        self.top.title(report.title)
        # 트레이로 숨겨진 withdrawn 부모에 transient를 걸면 창이 매핑되지 않아 grab_set이 실패함
        if self._parent_visible:
            self.top.transient(parent)
        self.top.resizable(False, False)

        self._build_ui()
        self._autosize()
        if not self._parent_visible:
            self.top.deiconify()
            self.top.lift()
            self.top.focus_force()
        try:
            self.top.grab_set()
        except tk.TclError:
            pass

        self.top.protocol("WM_DELETE_WINDOW", self._close)
        self.top.bind("<Escape>", lambda _e: self._close())
        self.top.bind("<Return>", lambda _e: self._close())

    @staticmethod
    def _is_parent_visible(parent: ttk.Window) -> bool:
        try:
            return bool(parent.winfo_viewable()) and parent.state() not in ("withdrawn", "iconic")
        except Exception:
            return False

    def _build_ui(self) -> None:
        body = ttk.Frame(self.top, padding=(20, 18, 20, 10))
        body.pack(fill=BOTH, expand=YES)

        ttk.Label(
            body,
            text=self._report.title,
            style="ErrorTitle.TLabel",
        ).pack(anchor="w")

        ttk.Label(
            body,
            text=self._report.summary,
            style="Body.TLabel",
            wraplength=420,
            justify=LEFT,
        ).pack(anchor="w", pady=(8, 0))

        recovery_box = ttk.LabelFrame(body, text="해결 방법", padding=(10, 8))
        recovery_box.pack(fill=X, pady=(12, 0))

        ttk.Label(
            recovery_box,
            text=self._report.recovery,
            style="Caption.TLabel",
            wraplength=396,
            justify=LEFT,
        ).pack(anchor="w")

        self._toggle_btn = ttk.Button(
            body,
            text="상세 정보 보기 ▾",
            bootstyle=(SECONDARY, LINK),
            command=self._toggle_detail,
        )
        self._toggle_btn.pack(anchor="w", pady=(10, 0))

        self._detail_frame = ttk.Frame(body)
        detail_scroll = ttk.Scrollbar(self._detail_frame, orient="vertical")
        detail_scroll.pack(side=RIGHT, fill=Y)

        self._detail_text = tk.Text(
            self._detail_frame,
            font=("Consolas", 9),
            height=7,
            width=54,
            wrap="word",
            yscrollcommand=detail_scroll.set,
        )
        self._detail_text.pack(side=LEFT, fill=BOTH, expand=YES)
        detail_scroll.configure(command=self._detail_text.yview)
        self._detail_text.insert("1.0", self._report.format_detail())
        self._detail_text.configure(state=DISABLED)

        btn_bar = ttk.Frame(self.top, padding=(20, 8, 20, 16))
        btn_bar.pack(fill=X)

        self._copy_btn = ttk.Button(
            btn_bar,
            text="로그 복사",
            bootstyle=(SECONDARY, OUTLINE),
            width=11,
            command=self._copy_log,
        )
        self._copy_btn.pack(side=LEFT)

        ttk.Button(
            btn_bar,
            text="닫기",
            bootstyle=PRIMARY,
            width=10,
            command=self._close,
        ).pack(side=RIGHT)

    def _toggle_detail(self) -> None:
        self._expanded = not self._expanded
        if self._expanded:
            self._detail_frame.pack(fill=BOTH, expand=YES, pady=(6, 0))
            self._toggle_btn.configure(text="상세 정보 숨기기 ▴")
        else:
            self._detail_frame.pack_forget()
            self._toggle_btn.configure(text="상세 정보 보기 ▾")
        self._autosize()

    def _copy_log(self) -> None:
        payload = (
            f"[{self._report.title}] {self._report.summary}\n"
            f"해결 방법: {self._report.recovery}\n\n"
            f"{self._report.format_detail()}"
        )
        try:
            self.top.clipboard_clear()
            self.top.clipboard_append(payload)
            self.top.update()
        except Exception:
            return

        if self._copy_after_id is not None:
            try:
                self.top.after_cancel(self._copy_after_id)
            except Exception:
                pass
            self._copy_after_id = None

        self._copy_btn.configure(text="복사됨")
        self._copy_after_id = self.top.after(1500, self._reset_copy_btn)

    def _reset_copy_btn(self) -> None:
        self._copy_after_id = None
        try:
            if self.top.winfo_exists():
                self._copy_btn.configure(text="로그 복사")
        except Exception:
            pass

    def _autosize(self) -> None:
        self.top.update_idletasks()
        self.top.geometry("")
        self.top.update_idletasks()
        w = self.top.winfo_reqwidth()
        h = self.top.winfo_reqheight()
        sw = self.top.winfo_screenwidth()
        sh = self.top.winfo_screenheight()
        w = min(w, int(sw * 0.9))
        h = min(h, int(sh * 0.85))
        if self._parent_visible:
            try:
                px = self._parent.winfo_rootx()
                py = self._parent.winfo_rooty()
                pw = self._parent.winfo_width()
                ph = self._parent.winfo_height()
                x = max(0, min(px + (pw - w) // 2, sw - w))
                y = max(0, min(py + (ph - h) // 2, sh - h))
            except Exception:
                x = max(0, (sw - w) // 2)
                y = max(0, (sh - h) // 2)
        else:
            x = max(0, (sw - w) // 2)
            y = max(0, (sh - h) // 2)
        self.top.geometry(f"{w}x{h}+{x}+{y}")

    def _close(self) -> None:
        if self._copy_after_id is not None:
            try:
                self.top.after_cancel(self._copy_after_id)
            except Exception:
                pass
            self._copy_after_id = None
        try:
            self.top.destroy()
        except Exception:
            pass


def show_error_dialog(
    parent: ttk.Window,
    operation: str,
    raw_error: str,
    context: Optional[dict[str, str]] = None,
) -> ErrorReport:
    report = errors.classify_error(operation, raw_error, context)
    errors.log_error(report)
    dlg = ErrorDetailDialog(parent, report)
    parent.wait_window(dlg.top)
    return report
