use super::*;

#[test]
fn cancelling_queued_login_reaches_the_request_before_service_is_ready() {
    let mut model = init();
    model.demo = false;
    model.worker_ready = true;
    let (tx, rx) = mpsc::sync_channel(1);
    model.jobs = Some(tx);
    model.begin_login();
    assert_eq!(model.login_phase(), LoginPhase::Preparing);
    model.cancel_login();
    assert_eq!(model.login_phase(), LoginPhase::Cancelling);
    let Command::Login { cancellation } = rx.try_recv().unwrap() else {
        panic!("Giriş isteği kuyrukta olmalı.");
    };
    assert!(cancellation.is_cancelled());
    assert!(!model.cancellation.is_cancelled());
}

#[test]
fn closing_model_cancels_and_joins_worker_even_when_event_queue_is_full() {
    let mut model = init();
    let cancellation = model.cancellation.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    let (ready_tx, ready_rx) = mpsc::channel();
    let cleaned = Arc::new(AtomicBool::new(false));
    let worker_cleaned = cleaned.clone();
    model.events = Some(rx);
    model.worker = Some(thread::spawn(move || {
        tx.send(Event::Finished {
            message: String::new(),
            error: false,
        })
        .unwrap();
        ready_tx.send(()).unwrap();
        assert!(
            tx.send(Event::Finished {
                message: String::new(),
                error: false
            })
            .is_err()
        );
        assert!(cancellation.is_cancelled());
        worker_cleaned.store(true, Ordering::Release);
    }));
    ready_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let (done_tx, done_rx) = mpsc::channel();
    let closer = thread::spawn(move || {
        drop(model);
        done_tx.send(()).unwrap();
    });
    done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("Pencere kapanışı işçiyi beklerken kilitlendi.");
    closer.join().unwrap();
    assert!(cleaned.load(Ordering::Acquire));
}

#[test]
fn explicit_shutdown_waits_for_cleanup_and_is_idempotent() {
    let mut model = init();
    let cancellation = model.cancellation.clone();
    let worker_cancellation = cancellation.clone();
    let cleaned = Arc::new(AtomicBool::new(false));
    let worker_cleaned = cleaned.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    let (ready_tx, ready_rx) = mpsc::channel();
    model.events = Some(rx);
    model.worker = Some(thread::spawn(move || {
        tx.send(Event::Finished {
            message: String::new(),
            error: false,
        })
        .unwrap();
        ready_tx.send(()).unwrap();
        assert!(
            tx.send(Event::Finished {
                message: String::new(),
                error: false,
            })
            .is_err()
        );
        assert!(worker_cancellation.is_cancelled());
        worker_cleaned.store(true, Ordering::Release);
    }));
    ready_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let (done_tx, done_rx) = mpsc::channel();
    let closer = thread::spawn(move || {
        model.shutdown();
        assert!(model.worker.is_none());
        assert!(model.events.is_none());
        assert!(model.jobs.is_none());
        assert!(!model.alive.load(Ordering::Acquire));
        model.shutdown();
        drop(model);
        done_tx.send(()).unwrap();
    });
    done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("Açık çıkış işçiyi beklerken kilitlendi.");
    closer.join().unwrap();
    assert!(cancellation.is_cancelled());
    assert!(cleaned.load(Ordering::Acquire));
}
