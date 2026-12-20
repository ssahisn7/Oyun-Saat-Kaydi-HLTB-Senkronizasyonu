// StatusNotifierItem and com.canonical.dbusmenu share GApplication's
// connection. GIO dispatches every handler on the GTK main context.
use super::*;
use glib::{Variant, variant::ObjectPath};
use std::collections::BTreeMap;

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const ITEM: &str = "/StatusNotifierItem";
const MENU: &str = "/MenuBar";
const DBUSMENU: &str = "com.canonical.dbusmenu";
const XML: &str = include_str!("tray.xml");
pub const ITEMS: [(Action, &str); 11] = [(Open, "Oyun Saat'i aç"), (Pause, "Duraklat"),
    (Sync, "HLTB'ye gönder"), (Startup, "Başlangıçta çalıştırmayı değiştir"),
    (Share, "Ortak kayıt klasörü…"), (Unshare, "Ortak kaydı kapat"),
    (Har, "Seçili oyunu HAR dosyasıyla bağla"), (InstallUpdate,"Güncelle"), (CheckUpdate, "Güncellemeleri denetle"),
    (AutoUpdate,"Otomatik güncelleme denetimi"), (Quit, "Çıkış")];

type Props = BTreeMap<String, Variant>;
fn entries(s: &State) -> Vec<(i32, Props)> {
    ITEMS.iter().enumerate().map(|(i, &(a, name))| {
        let label = if a == Pause && s.paused { "Devam" } else { name };
        let label = if a==InstallUpdate { s.updates.ready.as_ref().map(|r| format!("Güncelle ({})",r.manifest.version)).unwrap_or_else(|| label.into()) } else { label.to_string() };
        let mut props = Props::from([("label".into(), label.to_variant()), ("enabled".into(),
            (a != Pause || s.running()).to_variant()), ("visible".into(), ((a != Unshare || s.storage.active()) && (a != InstallUpdate || s.updates.ready.is_some())).to_variant())]);
        if a==AutoUpdate {
            props.insert("toggle-type".into(),"checkmark".to_variant());
            props.insert("toggle-state".into(),(if s.storage.auto_update_check() { 1i32 } else { 0 }).to_variant());
        }
        (i as i32 + 1, props)
    }).collect()
}

fn trigger(app: &Rc<App>, id: i32, name: &str) {
    if name == "clicked" {
        if let Some(&(a, _)) = ITEMS.get(id.wrapping_sub(1) as usize) {
            app.command(a)
        }
    }
}

fn menu(app: &Rc<App>, name: &str, p: Variant) -> Variant {
    let mut items = entries(&app.state.borrow());
    match name {
        "GetLayout" => {
            let root = p.child_get::<i32>(0);
            let mut props = Props::new();
            let mut children = vec![];
            if root == 0 {
                props.insert("children-display".into(), "submenu".to_variant());
                if p.child_get::<i32>(1) != 0 {
                    children = items.into_iter().map(|(id, props)|
                        (id, props, Vec::<Variant>::new()).to_variant()).collect();
                }
            } else if let Some((_, item)) = items.into_iter().find(|(id, _)| *id == root) {
                props = item
            }
            (app.revision.get(), (root, props, children)).to_variant()
        }
        "GetGroupProperties" => {
            let ids = p.child_get::<Vec<i32>>(0);
            items.retain(|(id, _)| ids.is_empty() || ids.contains(id));
            (items,).to_variant()
        }
        "GetProperty" => {
            let id = p.child_get::<i32>(0);
            let key = p.child_get::<String>(1);
            let value = items.into_iter().find(|(i, _)| *i == id).and_then(|(_, mut props)|
                props.remove(&key)).unwrap_or_else(|| "".to_variant());
            (value,).to_variant()
        }
        "AboutToShow" => (false,).to_variant(), "AboutToShowGroup" =>
            (Vec::<i32>::new(), Vec::<i32>::new()).to_variant(),
        "EventGroup" => {
            for (id, event, _, _) in p.child_get::<Vec<(i32, String, Variant, u32)>>(0) {
                trigger(app, id, &event)
            }
            (Vec::<i32>::new(),).to_variant()
        }
        _ => {
            trigger(app, p.child_get(0), &p.child_get::<String>(1));
            ().to_variant()
        }
    }
}

pub fn update(app: &App) {
    if !app.tray.get() { return }
    let rev = app.revision.get().wrapping_add(1);
    app.revision.set(rev);
    if let Some(bus) = &app.bus {
        let _ = bus.emit_signal(None, MENU, DBUSMENU, "LayoutUpdated",
            Some(&(rev, 0i32).to_variant()));
    }
}

fn export(app: &Rc<App>, bus: &gio::DBusConnection) -> Result<(), glib::Error> {
    let xml = gio::DBusNodeInfo::for_xml(XML)?;
    let a = app.clone();
    bus.register_object("/OyunSaat", &xml.lookup_interface(ID).unwrap()).method_call(move
        |_, _, _, _, name, _, reply| {
        if name == "Generation" {
            reply.return_value(Some(&(generation(env!("APP_VERSION")),).to_variant()))
        } else { reply.return_value(None); a.command(Quit) }
    }).build()?;
    let a = app.clone();
    bus.register_object(MENU, &xml.lookup_interface(DBUSMENU).unwrap()).property(|_, _, _,
        _, name| match name {
        "Version" => 3u32.to_variant(), "TextDirection" => "ltr".to_variant(),
        "IconThemePath" => Vec::<String>::new().to_variant(),
        _ => "normal".to_variant(),
    }).method_call(move |_, _, _, _, name, p, reply| reply.return_value(Some(&menu(&a, name, p)))).build()?;
    let a = app.clone();
    let icon = gfx::decode(include_bytes!("../../packaging/linux/io.github.ssahisn7.OyunSaat.png").to_vec(), 32,
        true).map(|p| {
        let mut bytes = p.read_pixel_bytes().to_vec();
        for rgba in bytes.chunks_exact_mut(4) {
            rgba.rotate_right(1)
        }
        vec![(32i32,32i32,bytes)]
    }).unwrap_or_default().to_variant();
    bus.register_object(ITEM, &xml.lookup_interface("org.kde.StatusNotifierItem").unwrap()).property(move
        |_, _, _, _, name| match name {
        "Category" => "ApplicationStatus".to_variant(), "Status" => "Active".to_variant(),
        "Id" => "oyun-saat".to_variant(), "Title" => TITLE.to_variant(),
        "Menu" => ObjectPath::try_from(MENU).unwrap().to_variant(), "ItemIsMenu" => false.to_variant(),
        "IconPixmap" => icon.clone(), "WindowId" => 0i32.to_variant(), "IconName" => ID.to_variant(),
        _ => "".to_variant(),
    }).method_call(move |_, _, _, _, name, _, reply| {
        if matches!(name,"Activate"|"SecondaryActivate") {
            a.show()
        }
        reply.return_value(None)
    }).build()?;
    Ok(())
}

pub fn register(app: &Rc<App>, hidden: bool) {
    let Some(bus) = &app.bus else { app.show(); return };
    if let Err(e) = export(app, bus) {
        eprintln!("Tepsi açılamadı. {e}");
        app.show();
        return
    }
    let a = app.clone();
    let b = app.clone();
    gio::bus_watch_name_on_connection(bus, WATCHER, gio::BusNameWatcherFlags::NONE, move |bus, _, _| {
        let a = a.clone();
        bus.call(Some(WATCHER), "/StatusNotifierWatcher", WATCHER,
            "RegisterStatusNotifierItem", Some(&(ITEM,).to_variant()),
            None, gio::DBusCallFlags::NONE, 3000, gio::Cancellable::NONE, move |result| {
            a.tray.set(result.is_ok());
            if result.is_err() { a.show() }
        });
    },
        move |_, _| {
        b.tray.set(false);
        let b = b.clone();
        glib::timeout_add_local_once(Duration::from_secs(3), move || if !b.tray.get() { b.show() });
    });
    if !hidden { app.show() }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bus_interfaces_parse() {
        let xml = super::gio::DBusNodeInfo::for_xml(super::XML).unwrap();
        for name in [super::ID, super::DBUSMENU, "org.kde.StatusNotifierItem"] {
            assert!(xml.lookup_interface(name).is_some())
        }
    }
}
