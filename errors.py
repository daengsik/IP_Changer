from __future__ import annotations

import os
import threading
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Optional


@dataclass
class ErrorReport:
    operation: str
    title: str
    summary: str
    recovery: str
    raw_error: str
    context: dict[str, str] = field(default_factory=dict)
    timestamp: str = ""

    def __post_init__(self) -> None:
        if not self.timestamp:
            self.timestamp = time.strftime("%Y-%m-%d %H:%M:%S")

    def format_detail(self) -> str:
        lines = [
            f"시각: {self.timestamp}",
            f"작업: {self.operation}",
        ]
        for key, value in self.context.items():
            if value is not None and str(value).strip() != "":
                lines.append(f"{key}: {value}")
        lines.append(f"원본 오류: {self.raw_error or '(없음)'}")
        return "\n".join(lines)


_ERROR_RULES: list[tuple[tuple[str, ...], str, str]] = [
    (
        ("already exists", "이미 있습니다", "duplicate", "5010"),
        "같은 IP 주소가 다른 어댑터나 시스템 설정에 남아 있어 적용하지 못했습니다.",
        "어댑터 목록을 새로고침하고, 연결이 끊긴 USB 어댑터가 있다면 장치 관리자(숨겨진 장치 표시)에서 정리한 뒤 다시 시도하세요.",
    ),
    (
        ("access is denied", "액세스가 거부", "unauthorized", "권한", "elevation"),
        "관리자 권한이 부족해 네트워크 설정을 변경할 수 없습니다.",
        "프로그램을 완전히 종료한 뒤 관리자 권한으로 다시 실행하세요.",
    ),
    (
        ("inconsistent parameters", "persistentstore", "dhcp enabled"),
        "어댑터가 연결 끊김 상태이면서 DHCP 설정과 충돌했습니다.",
        "LAN 케이블을 연결하거나 어댑터를 껐다 켠 뒤 다시 시도하세요.",
    ),
    (
        ("no msft_netadapter", "찾을 수 없", "not found", "cannot find", "does not exist"),
        "선택한 네트워크 어댑터를 찾을 수 없습니다.",
        "USB 어댑터가 분리되었거나 이름이 바뀌었을 수 있습니다. 새로고침 후 어댑터를 다시 선택하세요.",
    ),
    (
        ("세션이 종료", "세션이 예기치", "broken pipe"),
        "백그라운드 PowerShell 세션이 예기치 않게 중단되었습니다.",
        "다시 시도하면 세션이 자동으로 복구됩니다. 반복되면 프로그램을 재실행하세요.",
    ),
    (
        ("timed out", "시간이 초과", "timeout"),
        "네트워크 어댑터 응답 시간이 초과되었습니다.",
        "어댑터 상태를 확인하고 잠시 후 다시 시도하세요.",
    ),
]

_log_lock = threading.Lock()


def classify_error(
    operation: str,
    raw_error: str,
    context: Optional[dict[str, str]] = None,
) -> ErrorReport:
    text = str(raw_error or "").strip()
    lowered = text.lower()
    summary = f"{operation} 작업 중 시스템 오류가 발생했습니다."
    recovery = "아래 상세 정보를 확인하거나 어댑터를 새로고침한 뒤 다시 시도하세요."

    for patterns, rule_summary, rule_recovery in _ERROR_RULES:
        if any(pattern in lowered for pattern in patterns):
            summary = rule_summary
            recovery = rule_recovery
            break

    return ErrorReport(
        operation=operation,
        title=f"{operation} 실패",
        summary=summary,
        recovery=recovery,
        raw_error=text,
        context=dict(context or {}),
    )


def get_log_dir() -> Path:
    folder = Path(os.getenv("APPDATA") or os.path.expanduser("~")) / "IPChanger"
    folder.mkdir(parents=True, exist_ok=True)
    return folder


def get_log_path() -> Path:
    return get_log_dir() / "error.log"


def log_error(report: ErrorReport, max_lines: int = 200) -> Optional[Path]:
    block_lines = [
        "---",
        f"[{report.title}] {report.summary}",
        *report.format_detail().splitlines(),
    ]
    with _log_lock:
        try:
            path = get_log_path()
            existing = (
                path.read_text(encoding="utf-8", errors="replace").splitlines()
                if path.exists()
                else []
            )
            combined = existing + block_lines
            if max_lines > 0 and len(combined) > max_lines:
                combined = combined[-max_lines:]
            tmp = path.with_suffix(".log.tmp")
            tmp.write_text("\n".join(combined) + "\n", encoding="utf-8")
            os.replace(tmp, path)
            return path
        except OSError:
            return None
