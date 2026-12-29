use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    DuplicateAddress,
    AccessDenied,
    AdapterMissing,
    DhcpConflict,
    Timeout,
    NothingToRestore,
    Storage,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppError {
    pub kind: ErrorKind,
    pub detail: String,
}

impl AppError {
    pub fn new(kind: ErrorKind, detail: impl Into<String>) -> Self {
        Self { kind, detail: detail.into() }
    }

    /// Win32 오류 코드는 문구가 언어마다 달라지므로 숫자로 분류한다.
    pub fn from_win32(operation: &str, code: u32) -> Self {
        let kind = match code {
            5 | 740 | 0xE000_0235 => ErrorKind::AccessDenied,
            2 | 1168 | 1169 | 0xE000_020B => ErrorKind::AdapterMissing,
            183 | 5010 => ErrorKind::DuplicateAddress,
            121 | 258 | 1460 => ErrorKind::Timeout,
            _ => ErrorKind::Other,
        };
        Self::new(kind, format!("{operation}: Win32 오류 {code} (0x{code:08X})"))
    }

    /// netsh와 PowerShell이 남긴 문장을 분류한다. 한국어와 영어 Windows를 모두 다룬다.
    pub fn from_tool_output(text: &str) -> Self {
        const RULES: [(&[&str], ErrorKind); 5] = [
            (
                &["already exists", "이미 있습니다", "duplicate", "5010"],
                ErrorKind::DuplicateAddress,
            ),
            (
                &[
                    "access is denied",
                    "액세스가 거부",
                    "requires elevation",
                    "권한 상승",
                    "관리자 권한",
                ],
                ErrorKind::AccessDenied,
            ),
            (&["inconsistent parameters", "persistentstore"], ErrorKind::DhcpConflict),
            (
                &["no msft_netadapter", "찾을 수 없", "not found", "cannot find", "지정된 파일"],
                ErrorKind::AdapterMissing,
            ),
            (&["timed out", "timeout", "시간이 초과", "시간 초과"], ErrorKind::Timeout),
        ];
        let lowered = text.to_lowercase();
        let kind = RULES
            .iter()
            .find(|(needles, _)| needles.iter().any(|n| lowered.contains(n)))
            .map_or(ErrorKind::Other, |(_, kind)| *kind);
        Self::new(kind, text.trim())
    }

    pub fn summary(&self) -> &'static str {
        match self.kind {
            ErrorKind::DuplicateAddress => {
                "같은 IP가 다른 어댑터 설정에 남아 있어 적용하지 못했습니다."
            }
            ErrorKind::AccessDenied => "관리자 권한이 없어 네트워크 설정을 바꿀 수 없습니다.",
            ErrorKind::AdapterMissing => "선택한 어댑터를 찾을 수 없습니다.",
            ErrorKind::DhcpConflict => "케이블이 빠진 어댑터의 기존 DHCP 설정과 충돌했습니다.",
            ErrorKind::Timeout => "어댑터가 제시간에 응답하지 않았습니다.",
            ErrorKind::NothingToRestore => "되돌릴 이전 설정에 IP 정보가 없습니다.",
            ErrorKind::Storage => "설정 파일을 저장하지 못했습니다.",
            ErrorKind::Other => "Windows가 네트워크 설정 변경을 거부했습니다.",
        }
    }

    pub fn recovery(&self) -> &'static str {
        match self.kind {
            ErrorKind::DuplicateAddress => {
                "장치 관리자에서 '숨겨진 장치 표시'를 켜고, 쓰지 않는 USB 어댑터를 제거한 뒤 다시 적용하세요."
            }
            ErrorKind::AccessDenied => "프로그램을 완전히 종료한 뒤 관리자 권한으로 다시 실행하세요.",
            ErrorKind::AdapterMissing => "USB 어댑터가 꽂혀 있는지 확인하고 목록에서 다시 선택하세요.",
            ErrorKind::DhcpConflict => "LAN 케이블을 연결하거나, 어댑터를 껐다 켠 뒤 다시 적용하세요.",
            ErrorKind::Timeout => "어댑터 상태를 확인하고 잠시 후 다시 시도하세요.",
            ErrorKind::NothingToRestore => "IP를 직접 입력하거나 프리셋을 적용하세요.",
            ErrorKind::Storage => "디스크 여유 공간과 데이터 폴더의 쓰기 권한을 확인하세요.",
            ErrorKind::Other => "상세 내용을 확인하고, 어댑터를 껐다 켠 뒤 다시 시도하세요.",
        }
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.summary(), self.detail)
    }
}

pub type Result<T> = std::result::Result<T, AppError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_output_is_classified_in_both_languages() {
        let cases = [
            ("Instance MSFT_NetIPAddress already exists", ErrorKind::DuplicateAddress),
            ("개체가 이미 있습니다.", ErrorKind::DuplicateAddress),
            ("Access is denied.", ErrorKind::AccessDenied),
            ("요청한 작업을 수행하려면 권한 상승이 필요합니다", ErrorKind::AccessDenied),
            (
                "Inconsistent parameters PolicyStore PersistentStore and Dhcp Enabled",
                ErrorKind::DhcpConflict,
            ),
            ("No MSFT_NetAdapter objects found", ErrorKind::AdapterMissing),
            ("지정된 파일을 찾을 수 없습니다.", ErrorKind::AdapterMissing),
            ("something else", ErrorKind::Other),
        ];
        for (text, kind) in cases {
            assert_eq!(AppError::from_tool_output(text).kind, kind, "{text}");
        }
    }

    #[test]
    fn win32_codes_are_classified() {
        assert_eq!(AppError::from_win32("x", 5).kind, ErrorKind::AccessDenied);
        assert_eq!(AppError::from_win32("x", 5010).kind, ErrorKind::DuplicateAddress);
        assert_eq!(AppError::from_win32("x", 87).kind, ErrorKind::Other);
    }
}
