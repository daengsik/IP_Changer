#![windows_subsystem = "windows"]

use std::time::Instant;

use ipchanger::diagnose::{AppError, ErrorKind};
use ipchanger::shell::{self, Instance};
use ipchanger::store::Store;
use ipchanger::{app, net};

fn main() {
    let started = Instant::now();
    // 콘솔이 없는 프로그램이라 그냥 두면 비정상 종료가 아무 흔적 없이 끝난다.
    std::panic::set_hook(Box::new(|info| {
        let store = Store::open();
        let error = AppError::new(ErrorKind::Other, info.to_string());
        store.log_error("비정상 종료", &error, &[]);
        shell::message(&format!(
            "오류로 프로그램을 종료합니다. 기록은 아래 폴더의 error.log에 있습니다.\n\n{}",
            store.dir().display()
        ));
    }));
    let instance = match shell::claim_instance() {
        Instance::First(guard) => guard,
        Instance::Notified => return,
        Instance::OlderVersion => {
            shell::message(
                "IP Changer v2가 실행 중입니다.\n\n두 버전이 같은 프리셋 파일을 쓰므로 함께 켤 수 없습니다. \
                 트레이의 IP 아이콘에서 v2를 종료한 뒤 다시 실행하세요.",
            );
            return;
        }
    };
    if let Err(error) = app::run(net::system(), Store::open(), instance, started) {
        shell::message(&format!("화면을 열지 못했습니다.\n\n{error}"));
    }
}
