import os
import sys
import ctypes
import traceback


def is_admin() -> bool:
    try:
        return bool(ctypes.windll.shell32.IsUserAnAdmin())
    except OSError:
        return False


def _script_abs_path() -> str:
    if getattr(sys, "frozen", False):
        return sys.executable
    return os.path.abspath(sys.argv[0])


def elevate() -> bool:
    script = _script_abs_path()
    # cwd 미지정 시 승격 프로세스가 system32에서 시작해 스크립트를 찾지 못함
    cwd = os.path.dirname(script) or os.getcwd()

    if getattr(sys, "frozen", False):
        params = " ".join(f'"{a}"' for a in sys.argv[1:])
        target = script
    else:
        params_parts = [f'"{script}"'] + [f'"{a}"' for a in sys.argv[1:]]
        params = " ".join(params_parts)
        target = sys.executable

    result = ctypes.windll.shell32.ShellExecuteW(
        None, "runas", target, params, cwd, 1
    )
    return int(result) > 32


# Tk 8.6은 WM_DPICHANGED 미지원이므로 Per-Monitor V2 대신 System Aware 사용
_DPI_AWARENESS_CONTEXT_SYSTEM_AWARE = -2
_PROCESS_SYSTEM_DPI_AWARE = 1


def _set_dpi_awareness() -> None:
    try:
        if ctypes.windll.user32.SetProcessDpiAwarenessContext(
            ctypes.c_void_p(_DPI_AWARENESS_CONTEXT_SYSTEM_AWARE)
        ):
            return
    except (AttributeError, OSError):
        pass
    try:
        ctypes.windll.shcore.SetProcessDpiAwareness(_PROCESS_SYSTEM_DPI_AWARE)
        return
    except (AttributeError, OSError):
        pass
    try:
        ctypes.windll.user32.SetProcessDPIAware()
    except (AttributeError, OSError):
        pass


_MUTEX_NAME = "Local\\IPChanger_KDY_Single_Instance"
_ERROR_ALREADY_EXISTS = 183


def _acquire_single_instance_lock():
    try:
        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel32.CreateMutexW.restype = ctypes.c_void_p
        handle = kernel32.CreateMutexW(None, False, _MUTEX_NAME)
        if not handle:
            return object()
        err = ctypes.get_last_error()
        if err == _ERROR_ALREADY_EXISTS:
            kernel32.CloseHandle.argtypes = [ctypes.c_void_p]
            kernel32.CloseHandle(handle)
            return None
        return handle
    except (AttributeError, OSError):
        return object()


def _show_message(title: str, text: str, icon: int = 0x40) -> None:
    try:
        ctypes.windll.user32.MessageBoxW(None, text, title, icon)
    except Exception:
        pass


def _run() -> None:
    # DPI 선언 이후 import해야 Tk가 올바른 배율로 초기화됨
    from app import IPChangerApp
    IPChangerApp().run()


if __name__ == "__main__":
    if not is_admin():
        ok = elevate()
        if not ok:
            _show_message(
                "IP Changer",
                "관리자 권한 승격이 취소되었거나 실패했습니다.\n"
                "프로그램을 실행하려면 UAC 승인이 필요합니다.",
                0x30,
            )
        sys.exit(0)

    _set_dpi_awareness()

    lock = _acquire_single_instance_lock()
    if lock is None:
        _show_message(
            "IP Changer",
            "IP Changer 가 이미 실행 중입니다.\n\n"
            "트레이(작업 표시줄 우측 알림 영역)의 IP 아이콘을 클릭하면\n"
            "기존 인스턴스를 다시 띄울 수 있습니다 — UAC 재요청 없이 즉시 사용 가능합니다.",
            0x40,
        )
        sys.exit(0)

    try:
        _run()
    except SystemExit:
        raise
    except BaseException:
        _show_message(
            "IP Changer — 시작 실패",
            "프로그램 시작 중 오류가 발생했습니다:\n\n"
            + traceback.format_exc(),
            0x10,
        )
        sys.exit(1)
