use super::*;

fn click(runtime: &mut rune::Runtime<Model>, key: &str) {
    let (x, y) = runtime
        .find(key)
        .unwrap_or_else(|| panic!("Öğe bulunamadı: {key}"));
    runtime.pointer_down(x, y);
    runtime.pointer_up(x, y);
    for _ in 0..3 {
        runtime.frame(1.0 / 60.0);
    }
}

#[test]
fn switch_confirmation_queues_selected_profile_without_starting_google_login() {
    for width in [1240.0, 640.0] {
        for running in [false, true] {
            let mut model = init();
            crate::demo::dashboard(&mut model);
            model.demo = false;
            model.worker_ready = true;
            model.snapshot.app.running = running;
            model.selected = Some("studio".into());
            let (tx, rx) = mpsc::sync_channel(1);
            model.jobs = Some(tx);
            let mut runtime = rune::Runtime::new(
                model,
                crate::views::view,
                (width, 820.0),
                rune::Env::new(true, 1.0),
            );
            runtime.frame(0.0);
            runtime.frame(1.0 / 60.0);
            click(&mut runtime, "switch-account");
            assert_eq!(runtime.state.modal, Modal::Switch("studio".into()));
            assert!(rx.try_recv().is_err());
            click(&mut runtime, "confirm-modal");
            assert!(matches!(
                rx.try_recv().unwrap(),
                Command::Switch { name, stop } if name == "studio" && stop == running
            ));
            assert!(rx.try_recv().is_err());
            assert_eq!(runtime.state.modal, Modal::None);
            assert_eq!(runtime.state.login_phase(), LoginPhase::Idle);
            assert!(runtime.state.login_request.is_none());
            assert_eq!(runtime.state.snapshot.active.as_deref(), Some("main"));
        }
    }
}
