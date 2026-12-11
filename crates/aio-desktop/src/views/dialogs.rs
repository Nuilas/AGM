use super::{button, label, muted};
use crate::app::{Command, Modal, Model};
use rune::{El, ScrollSpec, col, row};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Dialog, Kit, Select, SelectAppearance, Switch, TextField,
    TextInput,
};
use std::path::PathBuf;

pub fn mount(s: &Model, k: &Kit, layers: &mut Vec<El>) {
    if s.modal == Modal::None {
        return;
    }
    let mut menu_layers = vec![];
    let (title,body)=match &s.modal {
        Modal::Add=>("Hesap ekle".to_string(),add(s,k)),
        Modal::Login=>("Google ile hesap ekle".to_string(),login(s,k)),
        Modal::Rename(name)=>{
            let old=name.clone();
            let body=col().gap(12.0).child(TextField::new("Yeni profil adı",&s.name).on_edit(|s:&mut Model|&mut s.name).build(k).key("rename-input"))
                .child(muted("Harf, rakam, nokta, alt çizgi ve kısa çizgi kullanın. En fazla 64 karakter.",k).wrap())
                .child(actions(k,"Kaydet",false,move|s|{
                    let new=s.name.text.trim().to_owned();
                    if let Err(e)=aio_core::util::safe_name(&new){s.message=e.to_string();s.error=true;return;}
                    s.modal=Modal::None;s.dispatch(Command::Rename{old:old.clone(),new});
                }));
            ("Profili yeniden adlandır".into(),body)
        }
        Modal::Delete(name)=>{let name=name.clone();("Profili sil".into(),col().gap(16.0).child(label(format!("'{}' profili ve kasadaki token silinecek. Bu işlem geri alınamaz.",account_label(s,&name)),k).wrap())
            .child(actions(k,"Profili sil",true,move|s|{s.modal=Modal::None;s.dispatch(Command::Delete(name.clone()));})))},
        Modal::Switch(name)=>{let name=name.clone();("Hesap değiştir".into(),col().gap(12.0)
            .child(label(format!("'{}' hesabına geçilecek.",account_label(s,&name)),k).wrap())
            .child(muted(if s.snapshot.app.running{"Antigravity kapatılacak. Kaydedilmemiş çalışmalarınızı önce kaydedin."}else{"Canlı OS oturumu bu hesaba geçirilecek."},k).wrap())
            .child(muted(if s.snapshot.settings.launch_after_switch{"Doğrulama başarılı olursa Antigravity yeniden açılacak. Skills, MCP ve projeler korunur."}else{"Doğrulama sonrası Antigravity kapalı kalacak. Skills, MCP ve projeler korunur."},k).wrap())
            .child(actions(k,if s.snapshot.app.running{"Kapat ve geç"}else{"Hesaba geç"},false,move|s|{s.modal=Modal::None;s.dispatch(Command::Switch { name: name.clone(), stop: s.snapshot.app.running });})))},
        Modal::Stop=>("Antigravity’yi kapat".into(),col().gap(14.0).child(label("Antigravity oturumu kapatılacak. Kaydedilmemiş çalışmalarınızı önce kaydedin. Süreçler zorla sonlandırılmaz.",k).wrap())
            .child(actions(k,"Antigravity’yi kapat",true,|s|{s.modal=Modal::None;s.dispatch(Command::Stop);}))),
        Modal::Settings=>("Ayarlar".into(),settings(s,k,&mut menu_layers)),
        Modal::Export=>("Hesapları dışa aktar".into(),export_dialog(s,k)),
        Modal::Import=>("Hesapları içe aktar".into(),import_dialog(s,k)),
        Modal::Doctor=>{
            let mut checks=col().gap(12.0);
            for check in &s.checks {checks=checks.child(col().gap(3.0).child(label(format!("{} {}",if check.ok{"✓"}else{"!"},check.name),k)).child(muted(&check.detail,k).wrap()).child(muted(check.hint.as_deref().unwrap_or(""),k).wrap()));}
            ("Ortam denetimi".into(),checks)
        }
        Modal::None=>return,
    };
    let body = if s.error && s.modal != Modal::Login {
        body.child(
            label(&s.message, k)
                .wrap()
                .padding(10.0)
                .fill(k.c.danger.bg)
                .radius(6.0),
        )
    } else {
        body
    };
    Dialog::new("main-modal", title)
        .open(true)
        .fit()
        .width(440.0)
        .click_outside(false)
        .child(body.padding(12.0).max_h(500.0).scroll(ScrollSpec {
            stick_bottom: false,
        }))
        .on_close(|s: &mut Model| s.close_modal())
        .build(k, layers);
    layers.extend(menu_layers);
}
fn add(s: &Model, k: &Kit) -> El {
    let available = s.snapshot.live.available;
    let caption = if s.snapshot.live.known_profile.is_some() {
        "Canlı hesabın token’ını güncelle"
    } else {
        "Canlı hesabı yakala"
    };
    col()
        .gap(10.0)
        .child(
            label(
                "Google hesabınızı tarayıcıda seçerek ekleyin. Mevcut canlı oturumunuz değişmez.",
                k,
            )
            .wrap(),
        )
        .child(
            Button::new("Google ile hesap ekle")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Regular)
                .disabled(!s.worker_ready())
                .on_press(|s: &mut Model| s.begin_login())
                .build(k)
                .key("login"),
        )
        .child(
            muted(
                if s.worker_ready() {
                    "Giriş hazır; ek dosya veya Google Cloud kurulumu gerekmiyor."
                } else {
                    "Uygulama hizmeti henüz hazır değil; başlangıç durumu ana ekranda gösteriliyor."
                },
                k,
            )
            .wrap(),
        )
        .child(label("Mevcut oturumu kaydet (isteğe bağlı)", k))
        .child(
            muted(
                s.snapshot
                    .live
                    .email
                    .as_deref()
                    .unwrap_or("Canlı oturum yok; Google ile yeni bir hesap ekleyebilirsiniz."),
                k,
            )
            .wrap_anywhere(),
        )
        .child(
            TextField::new("Profil adı", &s.name)
                .placeholder("hesap1")
                .on_edit(|s: &mut Model| &mut s.name)
                .build(k)
                .key("capture-name"),
        )
        .child(
            TextField::new("Görünen ad (isteğe bağlı)", &s.label)
                .placeholder("İş hesabı")
                .on_edit(|s: &mut Model| &mut s.label)
                .build(k)
                .key("capture-label"),
        )
        .child(button(caption, "capture", k, !available, |s| {
            let name = s.name.text.trim().to_owned();
            let label = s.label.text.trim().to_owned();
            if let Err(error) = aio_core::util::safe_name(&name) {
                s.message = error.to_string();
                s.error = true;
                return;
            }
            if label.chars().count() > 64 {
                s.message = "Görünen ad en fazla 64 karakter olabilir.".into();
                s.error = true;
                return;
            }
            let overwrite = s.snapshot.live.known_profile.as_deref() == Some(name.as_str());
            s.modal = Modal::None;
            s.dispatch(Command::Capture {
                name,
                label,
                overwrite,
            });
        }))
        .child(
            row()
                .gap(8.0)
                .justify_end()
                .flex_wrap()
                .child(button(
                    "Yedekten içe aktar",
                    "add-import-accounts",
                    k,
                    s.locked(),
                    |s| s.open(Modal::Import),
                ))
                .child(button("Vazgeç", "cancel-modal", k, false, |s| {
                    s.close_modal()
                })),
        )
}

fn login(s: &Model, k: &Kit) -> El {
    use crate::app::LoginPhase;
    let phase = s.login_phase();
    let title = match phase {
        LoginPhase::Preparing => "Google girişi açılıyor",
        LoginPhase::Waiting => "Google onayı bekleniyor",
        LoginPhase::Cancelling => "Giriş iptal ediliyor",
        LoginPhase::Success => "Hesap hazır",
        LoginPhase::Cancelled => "Giriş iptal edildi",
        LoginPhase::Failed => "Giriş tamamlanamadı",
        LoginPhase::Demo => "Google girişi önizlemesi",
        LoginPhase::Idle => "Google hesabınızı ekleyin",
    };
    let mut body = col().gap(16.0)
        .child(label(title, k).key("login-status").wrap())
        .child(muted(s.login_message(), k).key("login-message").wrap())
        .child(muted("Şifreniz yalnız Google’a girilir. Hesap bilgileri OS kasasında saklanır; canlı oturumunuz korunur.", k).wrap());
    if matches!(
        phase,
        LoginPhase::Preparing | LoginPhase::Waiting | LoginPhase::Cancelling
    ) {
        body = body.child(
            row()
                .gap(8.0)
                .flex_wrap()
                .child(button(
                    "Tarayıcıda aç",
                    "login-open-browser",
                    k,
                    s.login_url().is_none(),
                    |s| s.open_login_browser(),
                ))
                .child(button(
                    if phase == LoginPhase::Cancelling {
                        "İptal ediliyor…"
                    } else {
                        "Girişi iptal et"
                    },
                    "login-cancel",
                    k,
                    phase == LoginPhase::Cancelling,
                    |s| s.cancel_login(),
                )),
        );
    } else {
        let mut actions = row().gap(8.0).justify_end().flex_wrap();
        if s.startup_error().is_some() {
            if s.can_retry_startup() {
                actions = actions.child(button(
                    "Hizmeti yeniden dene",
                    "login-retry-service",
                    k,
                    false,
                    |s| s.retry_startup(),
                ));
            }
        } else if phase != LoginPhase::Demo {
            actions = actions.child(button(
                if phase == LoginPhase::Success {
                    "Başka hesap ekle"
                } else {
                    "Tekrar dene"
                },
                "login-retry",
                k,
                false,
                |s| s.begin_login(),
            ));
        }
        body = body.child(actions.child(button("Kapat", "close-login", k, false, |s| {
            s.close_modal()
        })));
    }
    body
}
fn section_card(title: &str, k: &Kit) -> El {
    col()
        .w_full()
        .gap(8.0)
        .px(10.0)
        .py(9.0)
        .radius(8.0)
        .fill(k.c.layer_01.alpha(0.65))
        .border(1.0, k.c.border_muted)
        .child(
            rune::text(title)
                .font(rune::TextStyle::new(11.0, 600.0))
                .color(k.c.text_muted),
        )
}

fn settings(s: &Model, k: &Kit, layers: &mut Vec<El>) -> El {
    let current = match s.draft.theme.as_str() {
        "light" => "Açık",
        "dark" => "Koyu",
        _ => "Sistem",
    };
    let theme = Select::new("theme", &["Sistem", "Açık", "Koyu"])
        .current(Some(current))
        .label("Görünüm")
        .appearance(SelectAppearance::Field)
        .open(s.theme_open)
        .on_toggle(|s: &mut Model| s.theme_open = !s.theme_open)
        .on_close(|s: &mut Model| s.theme_open = false)
        .on_choose(|s: &mut Model, value, _| {
            s.draft.theme = match value {
                "Açık" => "light",
                "Koyu" => "dark",
                _ => "auto",
            }
            .into();
            s.theme_open = false;
        })
        .build(k, layers);

    let quota_card = section_card("KOTA VE YENİLEME", k)
        .child(
            row()
                .gap(10.0)
                .w_full()
                .child(
                    TextField::new("Uyarı eşiği (%)", &s.warn)
                        .on_edit(|s: &mut Model| &mut s.warn)
                        .build(k)
                        .grow(1.0)
                        .min_w(0.0)
                        .key("warn-input"),
                )
                .child(
                    TextField::new("Kritik eşik (%)", &s.critical)
                        .on_edit(|s: &mut Model| &mut s.critical)
                        .build(k)
                        .grow(1.0)
                        .min_w(0.0)
                        .key("critical-input"),
                ),
        )
        .child(
            row()
                .gap(10.0)
                .w_full()
                .child(
                    TextField::new("Yenileme aralığı (sn)", &s.poll_seconds)
                        .on_edit(|s: &mut Model| &mut s.poll_seconds)
                        .build(k)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    TextField::new("Tüm hesaplar (sn)", &s.all_seconds)
                        .on_edit(|s: &mut Model| &mut s.all_seconds)
                        .build(k)
                        .grow(1.0)
                        .min_w(0.0),
                ),
        )
        .child(
            Switch::new(s.draft.auto_refresh_all)
                .label("Tüm hesapları otomatik yenile")
                .on_toggle(|s: &mut Model| s.draft.auto_refresh_all = !s.draft.auto_refresh_all)
                .build(k),
        );

    let general_card = section_card("GENEL", k)
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .gap(8.0)
                .child(label("Görünüm", k))
                .child(theme),
        )
        .child(
            Switch::new(s.draft.desktop_notifications)
                .label("Masaüstü bildirimleri")
                .on_toggle(|s: &mut Model| {
                    s.draft.desktop_notifications = !s.draft.desktop_notifications
                })
                .build(k),
        )
        .child(
            Switch::new(s.draft.launch_after_switch)
                .label("Geçişten sonra Antigravity’yi aç")
                .on_toggle(|s: &mut Model| {
                    s.draft.launch_after_switch = !s.draft.launch_after_switch
                })
                .build(k),
        );

    let mut system_actions = row()
        .gap(8.0)
        .flex_wrap()
        .w_full()
        .child(button(
            "Dışa aktar",
            "export-accounts",
            k,
            s.locked() || s.snapshot.accounts.is_empty(),
            |s| s.open(Modal::Export),
        ))
        .child(button(
            "İçe aktar",
            "import-accounts",
            k,
            s.locked(),
            |s| s.open(Modal::Import),
        ))
        .child(button("Ortamı denetle", "doctor", k, s.locked(), |s| {
            s.modal = Modal::None;
            s.dispatch(Command::Doctor);
        }))
        .child(button(
            if s.update_busy {
                "Denetleniyor…"
            } else {
                "Güncelleme denetle"
            },
            "check-update",
            k,
            s.locked() || s.update_busy,
            |s| {
                if s.demo {
                    s.update_status = Some("Demo modunda güncelleme denetimi kapalı.".into());
                    return;
                }
                s.update_busy = true;
                s.update_status = Some("GitHub Releases denetleniyor…".into());
                s.dispatch(Command::CheckUpdate);
            },
        ));
    if let Some(info) = s.update_info.as_ref().filter(|u| u.update_available) {
        let install_info = info.clone();
        let install_label = format!("v{} güncelle", info.latest_version);
        let disabled = s.locked() || s.update_busy;
        system_actions = system_actions.child(
            Button::new(install_label)
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Regular)
                .disabled(disabled)
                .on_press(move |s: &mut Model| {
                    if disabled {
                        return;
                    }
                    s.update_busy = true;
                    s.update_status = Some(format!(
                        "v{} indiriliyor ve SHA-256 doğrulanıyor…",
                        install_info.latest_version
                    ));
                    s.dispatch(Command::InstallUpdate(install_info.clone()));
                })
                .build(k)
                .key("install-update"),
        );
    }

    let system_note = match s.update_status.as_deref() {
        Some(status) => format!("v{} · {status}", aio_core::updater::CURRENT_VERSION),
        None => format!(
            "v{} · Token’lar OS kasasında saklanır; yedekler parolanızla şifrelenir.",
            aio_core::updater::CURRENT_VERSION
        ),
    };
    let system_card = section_card("YEDEKLEME VE SİSTEM", k)
        .child(system_actions)
        .child(muted(system_note, k).wrap());

    col()
        .gap(10.0)
        .w_full()
        .child(quota_card)
        .child(general_card)
        .child(system_card)
        .child(actions(k, "Ayarları kaydet", false, |s| s.save_settings()))
}
fn export_dialog(s: &Model, k: &Kit) -> El {
    col()
        .gap(10.0)
        .child(
            muted(
                "Tüm hesaplar ve token’lar parolanızla şifrelenerek tek dosyaya kaydedilir.",
                k,
            )
            .wrap(),
        )
        .child(
            col()
                .gap(4.0)
                .w_full()
                .child(
                    row()
                        .gap(8.0)
                        .justify_between()
                        .center_y()
                        .w_full()
                        .child(label("Kaydedilecek dosya", k))
                        .child(button(
                            "Konum seç…",
                            "export-browse",
                            k,
                            s.file_dialog_open,
                            |s| s.browse_transfer_path(true),
                        )),
                )
                .child(
                    TextInput::new(&s.transfer_path)
                        .placeholder("Kaydedilecek konumu seçin…")
                        .label("Yedek dosyası yolu")
                        .width(None)
                        .on_edit(|s: &mut Model| &mut s.transfer_path)
                        .build(k)
                        .key("export-path"),
                ),
        )
        .child(
            col()
                .gap(4.0)
                .child(label("Şifreleme parolası (en az 8 karakter)", k))
                .child(
                    TextInput::new(&s.passphrase)
                        .secure()
                        .label("Şifreleme parolası (en az 8 karakter)")
                        .width(None)
                        .on_edit(|s: &mut Model| &mut s.passphrase)
                        .build(k)
                        .key("export-passphrase"),
                ),
        )
        .child(
            col().gap(4.0).child(label("Parola (tekrar)", k)).child(
                TextInput::new(&s.passphrase_confirm)
                    .secure()
                    .label("Parola (tekrar)")
                    .width(None)
                    .on_edit(|s: &mut Model| &mut s.passphrase_confirm)
                    .build(k)
                    .key("export-passphrase-confirm"),
            ),
        )
        .child(actions(k, "Dışa aktar", false, |s| {
            let path_str = s.transfer_path.text.trim();
            if path_str.is_empty() {
                s.message = "Yedek dosyası yolu boş olamaz.".into();
                s.error = true;
                return;
            }
            if s.passphrase.text.chars().count() < aio_core::transfer::MIN_PASSPHRASE_LEN {
                s.message = "Parola en az 8 karakter olmalıdır.".into();
                s.error = true;
                return;
            }
            if s.passphrase.text != s.passphrase_confirm.text {
                s.message = "Parolalar eşleşmiyor.".into();
                s.error = true;
                return;
            }
            let path = PathBuf::from(path_str);
            let passphrase = aio_core::Secret::new(s.passphrase.text.as_str());
            s.clear_passphrases();
            s.modal = Modal::None;
            s.dispatch(Command::Export { path, passphrase });
        }))
}

fn import_dialog(s: &Model, k: &Kit) -> El {
    col()
        .gap(10.0)
        .child(
            muted(
                "Şifreli yedek dosyasından hesaplar kasaya eklenir. Canlı oturum değişmez.",
                k,
            )
            .wrap(),
        )
        .child(
            col()
                .gap(4.0)
                .w_full()
                .child(
                    row()
                        .gap(8.0)
                        .justify_between()
                        .center_y()
                        .w_full()
                        .child(label("Yedek dosyası", k))
                        .child(button(
                            "Dosya seç…",
                            "import-browse",
                            k,
                            s.file_dialog_open,
                            |s| s.browse_transfer_path(false),
                        )),
                )
                .child(
                    TextInput::new(&s.transfer_path)
                        .placeholder("Yedek dosyasını seçin…")
                        .label("Yedek dosyası yolu")
                        .width(None)
                        .on_edit(|s: &mut Model| &mut s.transfer_path)
                        .build(k)
                        .key("import-path"),
                ),
        )
        .child(
            col().gap(4.0).child(label("Yedek parolası", k)).child(
                TextInput::new(&s.passphrase)
                    .secure()
                    .label("Yedek parolası")
                    .width(None)
                    .on_edit(|s: &mut Model| &mut s.passphrase)
                    .build(k)
                    .key("import-passphrase"),
            ),
        )
        .child(
            Switch::new(s.transfer_overwrite)
                .label("Mevcut hesapların üzerine yaz")
                .on_toggle(|s: &mut Model| s.transfer_overwrite = !s.transfer_overwrite)
                .build(k)
                .key("import-overwrite"),
        )
        .child(actions(k, "İçe aktar", false, |s| {
            let path_str = s.transfer_path.text.trim();
            if path_str.is_empty() {
                s.message = "Yedek dosyası yolu boş olamaz.".into();
                s.error = true;
                return;
            }
            if s.passphrase.text.is_empty() {
                s.message = "Yedek parolası boş olamaz.".into();
                s.error = true;
                return;
            }
            let path = PathBuf::from(path_str);
            let passphrase = aio_core::Secret::new(s.passphrase.text.as_str());
            let overwrite = s.transfer_overwrite;
            s.clear_passphrases();
            s.modal = Modal::None;
            s.dispatch(Command::Import {
                path,
                passphrase,
                overwrite,
            });
        }))
}

fn actions(k: &Kit, title: &str, danger: bool, action: impl Fn(&mut Model) + 'static) -> El {
    row()
        .gap(8.0)
        .justify_end()
        .flex_wrap()
        .child(button("Vazgeç", "cancel-modal", k, false, |s| {
            s.close_modal()
        }))
        .child(
            Button::new(title)
                .variant(if danger {
                    ButtonVariant::Danger
                } else {
                    ButtonVariant::Contrast
                })
                .control_size(ControlSize::Regular)
                .on_press(action)
                .build(k)
                .key("confirm-modal"),
        )
}
fn account_label(s: &Model, name: &str) -> String {
    s.snapshot
        .accounts
        .iter()
        .find(|a| a.profile.name == name)
        .map(|a| a.profile.label.clone())
        .unwrap_or_else(|| name.to_owned())
}
