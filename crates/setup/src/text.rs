//! Everything the installer says, in English, Russian and Ukrainian.

use crate::trouble::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Ru,
    Uk,
}

pub const LANGS: [(Lang, &str, &str); 3] =
    [(Lang::En, "EN", "English"), (Lang::Ru, "RU", "Русский"), (Lang::Uk, "UK", "Українська")];

impl Lang {
    /// The language of Windows, as far as there is a translation.
    pub fn of_windows() -> Self {
        // The low ten bits are the language without its country.
        match unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3FF {
            0x22 => Lang::Uk,
            // Russian, Belarusian, Kazakh
            0x19 | 0x23 | 0x3F => Lang::Ru,
            _ => Lang::En,
        }
    }

    pub fn by_code(code: &str) -> Option<Self> {
        match code.to_ascii_lowercase().as_str() {
            "en" => Some(Lang::En),
            "ru" => Some(Lang::Ru),
            "uk" | "ua" => Some(Lang::Uk),
            _ => None,
        }
    }

    pub fn text(self) -> &'static Text {
        match self {
            Lang::En => &EN,
            Lang::Ru => &RU,
            Lang::Uk => &UK,
        }
    }
}

/// `{v}`, `{path}` and the like are filled in with [`fill`].
pub struct Text {
    pub title: &'static str,
    pub minimise: &'static str,
    pub close: &'static str,
    pub back: &'static str,
    pub cancel: &'static str,
    pub retry: &'static str,

    // Where to install.
    pub looking: &'static str,
    pub install_title: &'static str,
    pub install_body: &'static str,
    pub update_title: &'static str,
    pub update_body: &'static str,
    pub same_title: &'static str,
    pub same_body: &'static str,
    pub older_body: &'static str,
    pub choose: &'static str,
    pub another: &'static str,
    pub show_folder: &'static str,
    pub portable: &'static str,
    pub open_now: &'static str,
    pub has: &'static str,
    pub has_other: &'static str,
    pub too_old: &'static str,
    pub thirty_two: &'static str,
    pub arm: &'static str,
    pub rights: &'static str,
    pub install: &'static str,
    pub update: &'static str,
    pub repair: &'static str,
    pub remove_link: &'static str,
    pub not_in_folder: &'static str,
    pub pick_title: &'static str,
    pub no_obs_title: &'static str,
    pub no_obs_body: &'static str,
    pub get_obs: &'static str,

    // OBS is open.
    pub open_title: &'static str,
    pub open_install: &'static str,
    pub open_remove: &'static str,
    pub ask_to_close: &'static str,
    pub asked: &'static str,
    pub refused: &'static str,
    pub busy: &'static str,

    // The work.
    pub installing: &'static str,
    pub removing: &'static str,
    pub asking: &'static str,

    // The end.
    pub done_title: &'static str,
    pub done_body: &'static str,
    pub done_where: &'static str,
    pub start_obs: &'static str,

    // Removal.
    pub remove_title: &'static str,
    pub remove_body: &'static str,
    pub remove_choose: &'static str,
    pub remove_nothing: &'static str,
    pub keep: &'static str,
    pub keep_on: &'static str,
    pub keep_off: &'static str,
    pub remove: &'static str,
    pub removed_title: &'static str,
    pub removed_from: &'static str,
    pub removed_nothing: &'static str,
    pub settings_kept: &'static str,
    pub settings_deleted: &'static str,
    pub settings_shared: &'static str,
    pub settings_stuck: &'static str,
    pub sources_stay: &'static str,

    // Trouble.
    pub failed_install: &'static str,
    pub failed_remove: &'static str,
    pub in_use: [&'static str; 2],
    pub no_rights: [&'static str; 2],
    pub declined: [&'static str; 2],
    pub antivirus: [&'static str; 2],
    pub disk_full: [&'static str; 2],
    pub missing: [&'static str; 2],
    pub other: [&'static str; 2],
    pub restored: &'static str,
    pub not_restored: &'static str,
    pub log: &'static str,
    pub broken_title: &'static str,
    pub broken_body: &'static str,
    pub download: &'static str,
}

impl Text {
    /// What happened, and what to do about it.
    pub fn trouble(&self, kind: Kind) -> [&'static str; 2] {
        match kind {
            Kind::ObsRunning | Kind::InUse => self.in_use,
            Kind::NoRights => self.no_rights,
            Kind::Declined => self.declined,
            Kind::Antivirus => self.antivirus,
            Kind::DiskFull => self.disk_full,
            Kind::Missing => self.missing,
            Kind::Other => self.other,
        }
    }
}

/// Puts values in the place of `{name}`.
pub fn fill(text: &str, values: &[(&str, &str)]) -> String {
    values.iter().fold(text.to_owned(), |text, (name, value)| text.replace(&format!("{{{name}}}"), value))
}

pub const EN: Text = Text {
    title: "Stream Chat setup",
    minimise: "Minimise",
    close: "Close",
    back: "Back",
    cancel: "Cancel",
    retry: "Try again",

    looking: "Looking for OBS…",
    install_title: "Stream Chat for OBS",
    install_body: "YouTube, Twitch and Kick chat in one: on your stream and in a panel next to you.",
    update_title: "Update Stream Chat to {v}",
    update_body: "Your channels, styles and settings stay as they are.",
    same_title: "Stream Chat {v} is installed",
    same_body: "If something does not work, a repair puts the files in place again. Your settings stay as they are.",
    older_body: "The version you have is newer. This would replace it with an older one.",
    choose: "OBS on this computer",
    another: "Another folder…",
    show_folder: "Choose folder…",
    portable: "portable",
    open_now: "open now",
    has: "has {v}",
    has_other: "has another version",
    too_old: "Too old: the plugin needs OBS 30 or newer",
    thirty_two: "32-bit: the plugin needs the 64-bit OBS",
    arm: "OBS for ARM: the plugin does not run there",
    rights: "Windows will ask for administrator rights",
    install: "Install",
    update: "Update",
    repair: "Repair",
    remove_link: "Remove…",
    not_in_folder: "There is no OBS in that folder. It is the one with “bin” and “obs-plugins” in it.",
    pick_title: "The folder OBS Studio is in",
    no_obs_title: "OBS Studio was not found",
    no_obs_body: "If you have a portable OBS, show its folder: the one with “bin” and “obs-plugins” in it. If there is no OBS yet, install it first; this window will notice.",
    get_obs: "Download OBS",

    open_title: "OBS is open",
    open_install: "While OBS is open, its plugins cannot be changed. Close it, and the installation goes on by itself.",
    open_remove: "While OBS is open, its plugins cannot be changed. Close it, and the removal goes on by itself.",
    ask_to_close: "Close OBS",
    asked: "OBS was asked to close. If you are streaming or recording, it will ask you in its own window.",
    refused: "This OBS runs as administrator and takes no requests from here. Please close it yourself.",
    busy: "OBS is showing a window that waits for an answer. Please close OBS yourself.",

    installing: "Installing…",
    removing: "Removing…",
    asking: "Windows is asking for administrator rights. If you do not see the question, look in the taskbar.",

    done_title: "Stream Chat is installed",
    done_body: "In OBS, the chat is in the “Stream Chat” dock. If you do not see it, open the menu Docks → Stream Chat.",
    done_where: "Installed in",
    start_obs: "Start OBS",

    remove_title: "Remove Stream Chat?",
    remove_body: "The plugin will be removed from:",
    remove_choose: "Which OBS should it be removed from?",
    remove_nothing: "The plugin is in none of the OBS on this computer any more. Only its entry in the Windows list of apps is left, and that will be removed.",
    keep: "Keep my settings",
    keep_on: "Channels, styles, filters and the Twitch sign-in stay in case you come back.",
    keep_off: "Channels, styles, filters and the Twitch sign-in will be deleted for good.",
    remove: "Remove",
    removed_title: "Stream Chat was removed",
    removed_from: "Removed from",
    removed_nothing: "There were no plugin files left. The entry in the Windows list of apps was removed.",
    settings_kept: "Settings are still in",
    settings_deleted: "Settings deleted from",
    settings_shared: "Settings stayed because another OBS uses them",
    settings_stuck: "Settings could not be deleted completely from",
    sources_stay: "If there is a “Stream Chat” source on your scenes, delete it in OBS yourself.",

    failed_install: "It could not be installed",
    failed_remove: "It could not be removed",
    in_use: [
        "Another program is using this file:",
        "Close OBS and anything that may have opened this file, then try again.",
    ],
    no_rights: [
        "Windows does not allow changes here:",
        "Try again and agree when Windows asks for administrator rights. If that does not help, an antivirus is probably protecting the folder: allow this installer there.",
    ],
    declined: [
        "Administrator rights were not given.",
        "This OBS is in a protected folder, and nothing can be changed there without them. Press “Try again” and answer “Yes”.",
    ],
    antivirus: [
        "An antivirus removed or blocked this file:",
        "That happens to new programs without a paid signature. Restore the file and allow it (in Windows Security: Protection history), then try again.",
    ],
    disk_full: ["There is no room left on this disk:", "About 30 MB are needed. Free some space and try again."],
    missing: ["This folder or file is gone:", "Perhaps OBS was moved or deleted. Go back and choose it again."],
    other: ["Something went wrong here:", "Try again. If it does not help, send us the log file."],
    restored: "Nothing was changed: everything is as it was.",
    not_restored: "Not everything could be put back. Run the installer again to repair it.",
    log: "Log file",
    broken_title: "The installer is damaged",
    broken_body: "The file was not downloaded completely, or something changed it afterwards. Download it again.",
    download: "Download again",
};

pub const RU: Text = Text {
    title: "Установка Stream Chat",
    minimise: "Свернуть",
    close: "Закрыть",
    back: "Назад",
    cancel: "Отмена",
    retry: "Ещё раз",

    looking: "Ищем OBS…",
    install_title: "Stream Chat для OBS",
    install_body: "Чаты YouTube, Twitch и Kick в одном: на стриме и в панели у вас под рукой.",
    update_title: "Обновить Stream Chat до {v}",
    update_body: "Каналы, стили и настройки останутся как есть.",
    same_title: "Stream Chat {v} уже установлен",
    same_body: "Если что-то не работает, нажмите «Починить»: файлы встанут на место заново, настройки не тронутся.",
    older_body: "У вас стоит версия новее. Эта заменит её на старую.",
    choose: "OBS на этом компьютере",
    another: "Другая папка…",
    show_folder: "Указать папку…",
    portable: "портативный",
    open_now: "сейчас открыт",
    has: "стоит {v}",
    has_other: "стоит другая версия",
    too_old: "Слишком старый: нужен OBS 30 или новее",
    thirty_two: "32-битный: нужен 64-битный OBS",
    arm: "OBS для ARM: там плагин не работает",
    rights: "Windows спросит права администратора",
    install: "Установить",
    update: "Обновить",
    repair: "Починить",
    remove_link: "Удалить…",
    not_in_folder: "В этой папке нет OBS. Нужна та, где лежат «bin» и «obs-plugins».",
    pick_title: "Папка, где лежит OBS Studio",
    no_obs_title: "OBS Studio не нашёлся",
    no_obs_body: "Если у вас портативный OBS, покажите его папку: ту, где лежат «bin» и «obs-plugins». Если OBS ещё нет, сначала поставьте его: это окно само заметит.",
    get_obs: "Скачать OBS",

    open_title: "OBS открыт",
    open_install: "Пока OBS открыт, плагины в нём менять нельзя. Закройте его, и установка пойдёт дальше сама.",
    open_remove: "Пока OBS открыт, плагины в нём менять нельзя. Закройте его, и удаление пойдёт дальше само.",
    ask_to_close: "Закрыть OBS",
    asked: "Попросили OBS закрыться. Если идёт стрим или запись, он переспросит в своём окне.",
    refused: "Этот OBS запущен от имени администратора и отсюда не закрывается. Закройте его сами.",
    busy: "В OBS открыто окно, которое ждёт ответа. Закройте OBS сами.",

    installing: "Устанавливаем…",
    removing: "Удаляем…",
    asking: "Windows спрашивает права администратора. Если вопроса не видно, загляните в панель задач.",

    done_title: "Stream Chat установлен",
    done_body: "Чат в OBS живёт в панели «Stream Chat». Если её не видно, откройте меню «Док-панели» → Stream Chat.",
    done_where: "Установлен сюда",
    start_obs: "Запустить OBS",

    remove_title: "Удалить Stream Chat?",
    remove_body: "Плагин удалится отсюда:",
    remove_choose: "Из какого OBS удалить?",
    remove_nothing: "Плагина уже нет ни в одном OBS на этом компьютере. Осталась только строчка в списке программ Windows, её и уберём.",
    keep: "Оставить мои настройки",
    keep_on: "Каналы, стили, фильтры и вход в Twitch сохранятся, если решите вернуться.",
    keep_off: "Каналы, стили, фильтры и вход в Twitch удалятся насовсем.",
    remove: "Удалить",
    removed_title: "Stream Chat удалён",
    removed_from: "Удалён отсюда",
    removed_nothing: "Файлов плагина уже не было. Строчку в списке программ Windows убрали.",
    settings_kept: "Настройки остались здесь",
    settings_deleted: "Настройки удалены отсюда",
    settings_shared: "Настройки остались: ими пользуется другой OBS",
    settings_stuck: "Настройки удалились не полностью",
    sources_stay: "Если на сценах остался источник «Stream Chat», удалите его в OBS сами.",

    failed_install: "Не получилось установить",
    failed_remove: "Не получилось удалить",
    in_use: [
        "Этот файл занят другой программой:",
        "Закройте OBS и всё, что могло открыть этот файл, и попробуйте ещё раз.",
    ],
    no_rights: [
        "Windows не даёт ничего менять здесь:",
        "Попробуйте ещё раз и согласитесь, когда Windows спросит права администратора. Не помогло — скорее всего, папку защищает антивирус: разрешите в нём этот установщик.",
    ],
    declined: [
        "Права администратора не получены.",
        "Этот OBS стоит в защищённой папке, без прав там ничего не изменить. Нажмите «Ещё раз» и ответьте «Да».",
    ],
    antivirus: [
        "Антивирус удалил или заблокировал этот файл:",
        "Так бывает с новыми программами без платной подписи. Верните файл и разрешите его (в «Безопасности Windows» это «Журнал защиты»), потом попробуйте ещё раз.",
    ],
    disk_full: ["На этом диске кончилось место:", "Нужно около 30 МБ. Освободите место и попробуйте ещё раз."],
    missing: [
        "Этой папки или файла больше нет:",
        "Похоже, OBS перенесли или удалили. Вернитесь назад и выберите его заново.",
    ],
    other: ["Что-то пошло не так здесь:", "Попробуйте ещё раз. Если не поможет, пришлите нам файл журнала."],
    restored: "Ничего не изменилось: всё осталось как было.",
    not_restored: "Не всё удалось вернуть на место. Запустите установщик ещё раз, он починит.",
    log: "Журнал",
    broken_title: "Установщик повреждён",
    broken_body: "Файл скачался не полностью, или его потом что-то изменило. Скачайте его ещё раз.",
    download: "Скачать заново",
};

pub const UK: Text = Text {
    title: "Встановлення Stream Chat",
    minimise: "Згорнути",
    close: "Закрити",
    back: "Назад",
    cancel: "Скасувати",
    retry: "Ще раз",

    looking: "Шукаємо OBS…",
    install_title: "Stream Chat для OBS",
    install_body: "Чати YouTube, Twitch і Kick в одному: на стримі й у панелі у вас під рукою.",
    update_title: "Оновити Stream Chat до {v}",
    update_body: "Канали, стилі й налаштування залишаться як є.",
    same_title: "Stream Chat {v} уже встановлено",
    same_body: "Якщо щось не працює, натисніть «Полагодити»: файли стануть на місце заново, налаштування не зміняться.",
    older_body: "У вас стоїть новіша версія. Ця замінить її на стару.",
    choose: "OBS на цьому комп’ютері",
    another: "Інша папка…",
    show_folder: "Вказати папку…",
    portable: "портативний",
    open_now: "зараз відкритий",
    has: "стоїть {v}",
    has_other: "стоїть інша версія",
    too_old: "Застарий: потрібен OBS 30 або новіший",
    thirty_two: "32-бітний: потрібен 64-бітний OBS",
    arm: "OBS для ARM: там плагін не працює",
    rights: "Windows запитає права адміністратора",
    install: "Встановити",
    update: "Оновити",
    repair: "Полагодити",
    remove_link: "Видалити…",
    not_in_folder: "У цій папці немає OBS. Потрібна та, де лежать «bin» і «obs-plugins».",
    pick_title: "Папка, де лежить OBS Studio",
    no_obs_title: "OBS Studio не знайшовся",
    no_obs_body: "Якщо у вас портативний OBS, покажіть його папку: ту, де лежать «bin» і «obs-plugins». Якщо OBS ще немає, спершу встановіть його: це вікно саме помітить.",
    get_obs: "Завантажити OBS",

    open_title: "OBS відкритий",
    open_install: "Поки OBS відкритий, плагіни в ньому не змінити. Закрийте його, і встановлення піде далі саме.",
    open_remove: "Поки OBS відкритий, плагіни в ньому не змінити. Закрийте його, і видалення піде далі саме.",
    ask_to_close: "Закрити OBS",
    asked: "Попросили OBS закритися. Якщо йде стрим або запис, він перепитає у своєму вікні.",
    refused: "Цей OBS запущено від імені адміністратора, звідси його не закрити. Закрийте його самі.",
    busy: "В OBS відкрите вікно, яке чекає на відповідь. Закрийте OBS самі.",

    installing: "Встановлюємо…",
    removing: "Видаляємо…",
    asking: "Windows запитує права адміністратора. Якщо запиту не видно, гляньте на панель завдань.",

    done_title: "Stream Chat встановлено",
    done_body: "Чат в OBS живе в панелі «Stream Chat». Якщо її не видно, відкрийте меню «Панелі інтерфейсу» → Stream Chat.",
    done_where: "Встановлено сюди",
    start_obs: "Запустити OBS",

    remove_title: "Видалити Stream Chat?",
    remove_body: "Плагін буде видалено звідси:",
    remove_choose: "З якого OBS видалити?",
    remove_nothing: "Плагіна вже немає в жодному OBS на цьому комп’ютері. Залишився тільки рядок у списку програм Windows, його й приберемо.",
    keep: "Залишити мої налаштування",
    keep_on: "Канали, стилі, фільтри та вхід у Twitch збережуться, якщо вирішите повернутися.",
    keep_off: "Канали, стилі, фільтри та вхід у Twitch буде видалено назавжди.",
    remove: "Видалити",
    removed_title: "Stream Chat видалено",
    removed_from: "Видалено звідси",
    removed_nothing: "Файлів плагіна вже не було. Рядок у списку програм Windows прибрали.",
    settings_kept: "Налаштування залишилися тут",
    settings_deleted: "Налаштування видалено звідси",
    settings_shared: "Налаштування залишилися: ними користується інший OBS",
    settings_stuck: "Налаштування видалилися не повністю",
    sources_stay: "Якщо на сценах залишилося джерело «Stream Chat», видаліть його в OBS самі.",

    failed_install: "Не вдалося встановити",
    failed_remove: "Не вдалося видалити",
    in_use: [
        "Цей файл зайнятий іншою програмою:",
        "Закрийте OBS і все, що могло відкрити цей файл, та спробуйте ще раз.",
    ],
    no_rights: [
        "Windows не дає нічого змінювати тут:",
        "Спробуйте ще раз і погодьтеся, коли Windows запитає права адміністратора. Не допомогло — мабуть, папку захищає антивірус: дозвольте в ньому цей інсталятор.",
    ],
    declined: [
        "Права адміністратора не отримано.",
        "Цей OBS стоїть у захищеній папці, без прав там нічого не змінити. Натисніть «Ще раз» і дайте відповідь «Так».",
    ],
    antivirus: [
        "Антивірус видалив або заблокував цей файл:",
        "Так буває з новими програмами без платного підпису. Поверніть файл і дозвольте його (у «Безпеці Windows» це «Журнал захисту»), потім спробуйте ще раз.",
    ],
    disk_full: ["На цьому диску скінчилося місце:", "Потрібно близько 30 МБ. Звільніть місце та спробуйте ще раз."],
    missing: [
        "Цієї папки або файла вже немає:",
        "Схоже, OBS перенесли або видалили. Поверніться назад і виберіть його знову.",
    ],
    other: ["Щось пішло не так тут:", "Спробуйте ще раз. Якщо не допоможе, надішліть нам файл журналу."],
    restored: "Нічого не змінилося: усе залишилося як було.",
    not_restored: "Не все вдалося повернути на місце. Запустіть інсталятор ще раз, він полагодить.",
    log: "Журнал",
    broken_title: "Інсталятор пошкоджено",
    broken_body: "Файл завантажився не повністю, або його потім щось змінило. Завантажте його ще раз.",
    download: "Завантажити знову",
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_filled_in() {
        assert_eq!(fill(EN.has, &[("v", "2.0")]), "has 2.0");
        for (lang, ..) in LANGS {
            let text = lang.text();
            for with_version in [text.update_title, text.same_title, text.has] {
                assert!(with_version.contains("{v}"), "{lang:?}: {with_version}");
            }
        }
    }
}
