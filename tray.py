from __future__ import annotations

import threading
from typing import TYPE_CHECKING, Callable, Optional

import pystray
from PIL import Image, ImageDraw, ImageFont

import preset

if TYPE_CHECKING:
    from app import IPChangerApp


def _make_icon_image(size: int = 64) -> Image.Image:
    img = Image.new("RGBA", (size, size), (0, 120, 215, 255))
    draw = ImageDraw.Draw(img)

    font: Optional[ImageFont.ImageFont]
    for candidate in ("seguibl.ttf", "segoeuib.ttf", "arial.ttf"):
        try:
            font = ImageFont.truetype(candidate, int(size * 0.55))
            break
        except OSError:
            font = None
    if font is None:
        font = ImageFont.load_default()

    text = "IP"
    bbox = draw.textbbox((0, 0), text, font=font)
    tw = bbox[2] - bbox[0]
    th = bbox[3] - bbox[1]
    x = (size - tw) // 2 - bbox[0]
    y = (size - th) // 2 - bbox[1] - int(size * 0.05)
    draw.text((x, y), text, fill=(255, 255, 255, 255), font=font)
    return img


class TrayController:
    def __init__(self, app: "IPChangerApp"):
        self.app = app
        self.window = app.window
        self._icon: Optional[pystray.Icon] = None
        self._thread: Optional[threading.Thread] = None
        self._running = False

    @property
    def running(self) -> bool:
        return self._running

    def start(self) -> None:
        if self._running:
            return
        try:
            image = _make_icon_image()
            self._icon = pystray.Icon(
                name="IPChanger",
                icon=image,
                title=self._tooltip(),
                menu=self._build_menu(),
            )
            # Win11 + Python 3.13에서 run_detached 즉시 반환 회피를 위해 데몬 스레드로 run() 호출
            self._thread = threading.Thread(
                target=self._icon.run, daemon=True, name="ipchanger-tray"
            )
            self._thread.start()
            self._running = True
        except Exception:
            self._icon = None
            self._running = False

    def stop(self) -> None:
        if self._icon is not None:
            try:
                self._icon.stop()
            except Exception:
                pass
        self._icon = None
        self._running = False

    def refresh_menu(self) -> None:
        if self._icon is None:
            return
        try:
            self._icon.menu = self._build_menu()
            self._icon.title = self._tooltip()
            self._icon.update_menu()
        except Exception:
            pass

    def _tooltip(self) -> str:
        adapter = self.app.manual_tab.current_adapter if self.app.manual_tab else None
        cfg = self.app.manual_tab.get_current_config() if self.app.manual_tab else None
        if adapter and cfg and cfg.ip:
            return f"IP Changer\n{adapter}: {cfg.ip}"
        if adapter:
            return f"IP Changer\n{adapter}"
        return "IP Changer"

    def _build_menu(self) -> pystray.Menu:
        presets = preset.load_presets()

        preset_items: list[pystray.MenuItem] = []
        for i, p in enumerate(presets):
            preset_items.append(
                pystray.MenuItem(
                    self._preset_label(i, p),
                    self._make_preset_callback(i),
                    enabled=bool(p.get("ip_addr")),
                )
            )

        from app import CLOSE_ACTION_LABELS

        close_items: list[pystray.MenuItem] = []
        for value, label in CLOSE_ACTION_LABELS.items():
            close_items.append(
                pystray.MenuItem(
                    label,
                    self._make_close_action_callback(value),
                    checked=lambda _item, v=value: self.app.get_close_action() == v,
                    radio=True,
                )
            )

        return pystray.Menu(
            pystray.MenuItem("열기", self._cb_show, default=True),
            pystray.Menu.SEPARATOR,
            pystray.MenuItem("프리셋", pystray.Menu(*preset_items)),
            pystray.MenuItem("X 버튼 동작", pystray.Menu(*close_items)),
            pystray.Menu.SEPARATOR,
            pystray.MenuItem("종료", self._cb_quit),
        )

    @staticmethod
    def _preset_label(idx: int, p: dict) -> str:
        name = p.get("name") or f"프리셋 {idx + 1}"
        ip = p.get("ip_addr") or "(비어 있음)"
        return f"{idx + 1}. {name} — {ip}"

    def _dispatch(self, fn: Callable[[], None]) -> None:
        # 트레이 스레드에서 tk 위젯을 직접 조작하지 않도록 메인 스레드로 디스패치
        try:
            self.window.after(0, fn)
        except Exception:
            pass

    def _cb_show(self, _icon: pystray.Icon, _item: pystray.MenuItem) -> None:
        self._dispatch(self.app.show_window)

    def _cb_quit(self, _icon: pystray.Icon, _item: pystray.MenuItem) -> None:
        self._dispatch(self.app.quit_app)

    def _make_preset_callback(self, idx: int):
        def _cb(_icon: pystray.Icon, _item: pystray.MenuItem) -> None:
            self._dispatch(lambda: self.app.apply_preset_from_tray(idx))
        return _cb

    def _make_close_action_callback(self, value: str):
        def _cb(_icon: pystray.Icon, _item: pystray.MenuItem) -> None:
            self._dispatch(lambda: self.app._set_close_action(value))
        return _cb
