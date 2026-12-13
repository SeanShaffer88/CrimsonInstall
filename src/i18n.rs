//! Built-in translations of the installer window's own text (v0.9.0).
//!
//! Program-specific text (tagline, messages, post-install labels) comes
//! from installer.toml `key.<lang>` overrides; everything the installer
//! itself says lives here. English is the fallback for every key.

/// Supported languages: (code, native name), in table column order.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("en", "English"),
    ("es", "Español"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("it", "Italiano"),
    ("pt-BR", "Português (Brasil)"),
    ("ru", "Русский"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("zh-Hans", "简体中文"),
];

pub fn codes() -> Vec<&'static str> {
    LANGUAGES.iter().map(|(c, _)| *c).collect()
}

/// Map a language tag to a supported code: exact codes case-insensitively,
/// then by primary subtag (`de-AT` -> `de`, `pt` -> `pt-BR`, `zh-CN` ->
/// `zh-Hans`). `None` when the language is not supported.
pub fn normalize(tag: &str) -> Option<&'static str> {
    let t = tag.trim().replace('_', "-");
    if t.is_empty() {
        return None;
    }
    if let Some((c, _)) = LANGUAGES.iter().find(|(c, _)| c.eq_ignore_ascii_case(&t)) {
        return Some(c);
    }
    let primary = t.split('-').next().unwrap_or("").to_ascii_lowercase();
    match primary.as_str() {
        "pt" => Some("pt-BR"),
        "zh" => Some("zh-Hans"),
        p => LANGUAGES.iter().find(|(c, _)| *c == p).map(|(c, _)| *c),
    }
}

/// Windows primary language id (low 10 bits of a LANGID) to a code.
pub fn from_langid(langid: u16) -> Option<&'static str> {
    Some(match langid & 0x3ff {
        0x09 => "en",
        0x0a => "es",
        0x0c => "fr",
        0x07 => "de",
        0x10 => "it",
        0x16 => "pt-BR",
        0x19 => "ru",
        0x11 => "ja",
        0x12 => "ko",
        0x04 => "zh-Hans",
        _ => return None,
    })
}

/// The language to start in: the system language when the installer
/// offers it, else the first offered language, else English.
pub fn pick_initial(offered: &[String], system: Option<&str>) -> String {
    if let Some(sys) = system {
        if offered.iter().any(|l| l == sys) {
            return sys.to_string();
        }
    }
    offered.first().cloned().unwrap_or_else(|| "en".to_string())
}

pub fn native_name(code: &str) -> &'static str {
    LANGUAGES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, n)| *n)
        .unwrap_or("English")
}

fn column(code: &str) -> usize {
    LANGUAGES.iter().position(|(c, _)| *c == code).unwrap_or(0)
}

/// The text for `key` in `lang` (English when missing; the key itself
/// when unknown, so a typo is visible rather than blank).
pub fn t(lang: &str, key: &str) -> &'static str {
    match TABLE.iter().find(|(k, _)| *k == key) {
        Some((_, row)) => {
            let s = row[column(lang)];
            if s.is_empty() {
                row[0]
            } else {
                s
            }
        }
        None => "?",
    }
}

/// `t` with `{0}`, `{1}`, ... replaced by `args`.
pub fn f(lang: &str, key: &str, args: &[&str]) -> String {
    let mut s = t(lang, key).to_string();
    for (i, a) in args.iter().enumerate() {
        s = s.replace(&format!("{{{i}}}"), a);
    }
    s
}

/// Every key, for tests.
pub fn keys() -> Vec<&'static str> {
    TABLE.iter().map(|(k, _)| *k).collect()
}

/// The row for `key` (tests check placeholders per language).
pub fn row(key: &str) -> Option<&'static [&'static str; 10]> {
    TABLE.iter().find(|(k, _)| *k == key).map(|(_, r)| r)
}

// Columns: en, es, fr, de, it, pt-BR, ru, ja, ko, zh-Hans.
type Row = (&'static str, [&'static str; 10]);
#[rustfmt::skip]
const TABLE: &[Row] = &[
    ("title", [
        "{0} Setup",
        "Instalación de {0}",
        "Installation de {0}",
        "{0} Setup",
        "Installazione di {0}",
        "Instalação do {0}",
        "Установка {0}",
        "{0} セットアップ",
        "{0} 설치",
        "{0} 安装程序",
    ]),
    ("setup", [
        "Setup", "Instalación", "Installation", "Setup", "Installazione",
        "Instalação", "Установка", "セットアップ", "설치", "安装程序",
    ]),
    ("continue", [
        "Continue", "Continuar", "Continuer", "Weiter", "Continua",
        "Continuar", "Далее", "続行", "계속", "继续",
    ]),
    ("update", [
        "Update",
        "Actualizar",
        "Mettre à jour",
        "Aktualisieren",
        "Aggiorna",
        "Atualizar",
        "Обновить",
        "更新",
        "업데이트",
        "更新",
    ]),
    ("installedScopeUser", [
        "For me only",
        "Solo para mí",
        "Pour moi uniquement",
        "Nur für mich",
        "Solo per me",
        "Somente para mim",
        "Только для меня",
        "自分のみ",
        "나만 사용",
        "仅供我使用",
    ]),
    ("installedScopeSystem", [
        "For all users",
        "Para todos los usuarios",
        "Pour tous les utilisateurs",
        "Für alle Benutzer",
        "Per tutti gli utenti",
        "Para todos os usuários",
        "Для всех пользователей",
        "すべてのユーザー",
        "모든 사용자",
        "供所有用户使用",
    ]),
    ("installedVersionUnknown", [
        "Unknown version",
        "Versión desconocida",
        "Version inconnue",
        "Unbekannte Version",
        "Versione sconosciuta",
        "Versão desconhecida",
        "Версия неизвестна",
        "不明なバージョン",
        "버전 알 수 없음",
        "版本未知",
    ]),
    ("scopeDataNote", [
        "Setup does not move app data. The app can use the same settings in either scope.",
        "El instalador no mueve los datos. La aplicación puede usar la misma configuración en ambos tipos de instalación.",
        "Le programme d’installation ne déplace pas les données. L’application peut utiliser les mêmes paramètres dans les deux modes.",
        "Setup verschiebt keine App-Daten. Die App kann in beiden Installationsarten dieselben Einstellungen verwenden.",
        "Il programma di installazione non sposta i dati. L’app può usare le stesse impostazioni in entrambi i tipi di installazione.",
        "O instalador não move os dados. O aplicativo pode usar as mesmas configurações nos dois tipos de instalação.",
        "Установщик не переносит данные. Приложение может использовать одни и те же настройки при обоих типах установки.",
        "セットアップはアプリのデータを移動しません。どちらのインストールでも、アプリは同じ設定を使用する場合があります。",
        "설치 프로그램은 앱 데이터를 옮기지 않습니다. 앱은 두 설치 범위에서 같은 설정을 사용할 수 있습니다.",
        "安装程序不会移动应用数据。两种安装范围下，应用都可能使用相同的设置。",
    ]),
    ("scopeUseExisting", [
        "Update the existing copy, or uninstall it before changing the folder or scope.",
        "Actualice la copia instalada o desinstálela antes de cambiar la carpeta o el tipo de instalación.",
        "Mettez à jour la copie installée ou désinstallez-la avant de changer de dossier ou de mode.",
        "Aktualisieren Sie die installierte Kopie oder deinstallieren Sie sie, bevor Sie Ordner oder Installationsart ändern.",
        "Aggiorna la copia installata o disinstallala prima di cambiare cartella o tipo di installazione.",
        "Atualize a cópia instalada ou desinstale-a antes de mudar a pasta ou o tipo de instalação.",
        "Обновите установленную копию или удалите её, прежде чем менять папку или тип установки.",
        "既存のコピーを更新するか、フォルダーやインストール範囲を変える前にアンインストールしてください。",
        "설치된 앱을 업데이트하거나, 설치 폴더 또는 범위를 바꾸기 전에 제거하세요.",
        "请更新已安装的副本，或在更改文件夹或安装范围前将其卸载。",
    ]),
    ("scopeLegacy", [
        "An older version of this app is installed. Uninstall it from Windows Settings, then run Setup again.",
        "Hay una versión anterior de esta aplicación instalada. Desinstálela desde Configuración de Windows y vuelva a ejecutar el instalador.",
        "Une ancienne version de cette application est installée. Désinstallez-la dans les Paramètres Windows, puis relancez l’installation.",
        "Eine ältere Version dieser App ist installiert. Deinstallieren Sie sie in den Windows-Einstellungen und starten Sie das Setup erneut.",
        "È installata una versione precedente di questa app. Disinstallala dalle Impostazioni di Windows, quindi riavvia il programma di installazione.",
        "Uma versão antiga deste aplicativo está instalada. Desinstale-a nas Configurações do Windows e execute a instalação novamente.",
        "Установлена старая версия приложения. Удалите её в параметрах Windows и запустите установку снова.",
        "このアプリの古いバージョンがインストールされています。Windows の設定からアンインストールして、もう一度セットアップを実行してください。",
        "이 앱의 이전 버전이 설치되어 있습니다. Windows 설정에서 제거한 후 설치 프로그램을 다시 실행하세요.",
        "已安装此应用的旧版本。请在 Windows 设置中将其卸载，然后重新运行安装程序。",
    ]),
    ("scopeLocked", [
        "To change the scope, uninstall this copy first.",
        "Para cambiar el tipo de instalación, desinstale primero esta copia.",
        "Pour changer de mode, désinstallez d’abord cette copie.",
        "Für eine andere Installationsart müssen Sie diese Kopie zuerst deinstallieren.",
        "Per cambiare tipo di installazione, disinstalla prima questa copia.",
        "Para mudar o tipo de instalação, desinstale esta cópia primeiro.",
        "Чтобы изменить тип установки, сначала удалите эту копию.",
        "インストール範囲を変えるには、先にこのコピーをアンインストールしてください。",
        "설치 범위를 바꾸려면 설치된 앱을 먼저 제거하세요.",
        "若要更改安装范围，请先卸载此副本。",
    ]),
    ("scopeBlocked", [
        "Uninstall one copy before you run Setup again.",
        "Desinstale una copia antes de ejecutar de nuevo el instalador.",
        "Désinstallez une copie avant de relancer l’installation.",
        "Deinstallieren Sie eine Kopie, bevor Sie Setup erneut ausführen.",
        "Disinstalla una copia prima di eseguire di nuovo il programma di installazione.",
        "Desinstale uma cópia antes de executar o instalador de novo.",
        "Удалите одну копию перед повторным запуском установщика.",
        "セットアップを再実行する前に、いずれかのコピーをアンインストールしてください。",
        "설치를 다시 시작하기 전에 설치된 앱 중 하나를 제거하세요.",
        "请先卸载其中一个副本，再运行安装程序。",
    ]),

    ("readLicense", [
        "Read License", "Leer la licencia", "Lire la licence", "Lizenz lesen",
        "Leggi la licenza", "Ler a licença", "Лицензия", "ライセンスを読む",
        "라이선스 보기", "阅读许可协议",
    ]),
    ("version", [
        "Version {0}", "Versión {0}", "Version {0}", "Version {0}", "Versione {0}",
        "Versão {0}", "Версия {0}", "バージョン {0}", "버전 {0}", "版本 {0}",
    ]),
    ("language", [
        "Language: {0}  ▾", "Idioma: {0}  ▾", "Langue : {0}  ▾", "Sprache: {0}  ▾",
        "Lingua: {0}  ▾", "Idioma: {0}  ▾", "Язык: {0}  ▾", "言語: {0}  ▾",
        "언어: {0}  ▾", "语言：{0}  ▾",
    ]),
    ("licenseHeading", [
        "License Agreement", "Acuerdo de licencia", "Contrat de licence",
        "Lizenzvereinbarung", "Contratto di licenza", "Contrato de licença",
        "Лицензионное соглашение", "使用許諾契約", "사용권 계약", "许可协议",
    ]),
    ("back", [
        "Back", "Atrás", "Retour", "Zurück", "Indietro",
        "Voltar", "Назад", "戻る", "뒤로", "上一步",
    ]),
    ("optionsHeading", [
        "Installation Options", "Opciones de instalación", "Options d'installation",
        "Installationsoptionen", "Opzioni di installazione", "Opções de instalação",
        "Параметры установки", "インストール オプション", "설치 옵션", "安装选项",
    ]),
    ("scopeUser", [
        "Install for me only  (%LocalAppData%)",
        "Instalar solo para mí  (%LocalAppData%)",
        "Installer pour moi seulement  (%LocalAppData%)",
        "Nur für mich installieren  (%LocalAppData%)",
        "Installa solo per me  (%LocalAppData%)",
        "Instalar só para mim  (%LocalAppData%)",
        "Только для меня  (%LocalAppData%)",
        "自分だけにインストール  (%LocalAppData%)",
        "나만 사용하도록 설치  (%LocalAppData%)",
        "仅为我安装  (%LocalAppData%)",
    ]),
    ("scopeSystem", [
        "Install for all users  (Program Files, needs admin)",
        "Instalar para todos  (Program Files, requiere admin.)",
        "Installer pour tous  (Program Files, admin requis)",
        "Für alle Benutzer  (Program Files, Adminrechte)",
        "Installa per tutti  (Program Files, serve admin)",
        "Instalar para todos  (Program Files, requer admin)",
        "Для всех  (Program Files, нужны права админа)",
        "すべてのユーザー  (Program Files、管理者権限が必要)",
        "모든 사용자  (Program Files, 관리자 권한 필요)",
        "为所有用户安装  (Program Files，需要管理员权限)",
    ]),
    ("browse", [
        "Browse...", "Examinar...", "Parcourir...", "Durchsuchen...", "Sfoglia...",
        "Procurar...", "Обзор...", "参照...", "찾아보기...", "浏览...",
    ]),
    ("desktop", [
        "Create Desktop shortcut",
        "Crear acceso directo en el escritorio",
        "Créer un raccourci sur le Bureau",
        "Desktopverknüpfung erstellen",
        "Crea collegamento sul desktop",
        "Criar atalho na área de trabalho",
        "Ярлык на рабочем столе",
        "デスクトップにショートカットを作成",
        "바탕 화면 바로 가기 만들기",
        "创建桌面快捷方式",
    ]),
    ("startMenu", [
        "Create Start Menu shortcut",
        "Crear acceso directo en el menú Inicio",
        "Créer un raccourci dans le menu Démarrer",
        "Startmenüverknüpfung erstellen",
        "Crea collegamento nel menu Start",
        "Criar atalho no menu Iniciar",
        "Ярлык в меню «Пуск»",
        "スタート メニューにショートカットを作成",
        "시작 메뉴 바로 가기 만들기",
        "创建“开始”菜单快捷方式",
    ]),
    ("autostart", [
        "Auto-start at Windows login",
        "Iniciar al entrar en Windows",
        "Lancer à l'ouverture de session",
        "Bei der Windows-Anmeldung starten",
        "Avvia all'accesso a Windows",
        "Iniciar com o Windows",
        "Запускать при входе в Windows",
        "Windows へのサインイン時に起動",
        "Windows 로그인 시 자동 시작",
        "登录 Windows 时自动启动",
    ]),
    ("tray", [
        "Run in system tray",
        "Ejecutar en la bandeja del sistema",
        "Exécuter dans la zone de notification",
        "Im Infobereich ausführen",
        "Esegui nell'area di notifica",
        "Executar na bandeja do sistema",
        "Работать в области уведомлений",
        "通知領域で実行",
        "알림 영역에서 실행",
        "在系统托盘中运行",
    ]),
    ("minimized", [
        "Start minimized to system tray",
        "Iniciar minimizado en la bandeja",
        "Démarrer réduit dans la zone de notification",
        "Minimiert im Infobereich starten",
        "Avvia ridotto nell'area di notifica",
        "Iniciar minimizado na bandeja",
        "Запускать свёрнутым в трей",
        "通知領域に最小化して起動",
        "알림 영역에 최소화하여 시작",
        "启动时最小化到托盘",
    ]),
    ("associate", [
        "Associate file types ({0})",
        "Asociar tipos de archivo ({0})",
        "Associer les types de fichiers ({0})",
        "Dateitypen verknüpfen ({0})",
        "Associa tipi di file ({0})",
        "Associar tipos de arquivo ({0})",
        "Связать типы файлов ({0})",
        "ファイルの種類を関連付ける ({0})",
        "파일 형식 연결 ({0})",
        "关联文件类型 ({0})",
    ]),
    ("verbs", [
        "Right-click: {0}", "Clic derecho: {0}", "Clic droit : {0}",
        "Rechtsklick: {0}", "Clic destro: {0}", "Clique direito: {0}",
        "Правый клик: {0}", "右クリック: {0}", "마우스 오른쪽 버튼: {0}", "右键菜单：{0}",
    ]),
    ("install", [
        "Install", "Instalar", "Installer", "Installieren", "Installa",
        "Instalar", "Установить", "インストール", "설치", "安装",
    ]),
    ("found", [
        "{0}  ✓ already installed",
        "{0}  ✓ ya instalado",
        "{0}  ✓ déjà installé",
        "{0}  ✓ bereits installiert",
        "{0}  ✓ già installato",
        "{0}  ✓ já instalado",
        "{0}  ✓ уже установлено",
        "{0}  ✓ インストール済み",
        "{0}  ✓ 이미 설치됨",
        "{0}  ✓ 已安装",
    ]),
    ("installing", [
        "Installing...", "Instalando...", "Installation...", "Installation läuft...",
        "Installazione...", "Instalando...", "Установка...", "インストールしています...",
        "설치하는 중...", "正在安装...",
    ]),
    ("extracting", [
        "Extracting {0} - {1} of {2} files ({3}%)",
        "Extrayendo {0} - {1} de {2} archivos ({3}%)",
        "Extraction de {0} - {1} sur {2} fichiers ({3} %)",
        "Entpacke {0} - {1} von {2} Dateien ({3} %)",
        "Estrazione di {0} - {1} di {2} file ({3}%)",
        "Extraindo {0} - {1} de {2} arquivos ({3}%)",
        "Распаковка {0} — {1} из {2} файлов ({3}%)",
        "{0} を展開中 - {2} 個中 {1} 個 ({3}%)",
        "{0} 압축 해제 중 - {2}개 중 {1}개 ({3}%)",
        "正在解压 {0} - 第 {1}/{2} 个文件 ({3}%)",
    ]),
    ("preparing", [
        "Preparing the installation...",
        "Preparando la instalación...",
        "Préparation de l’installation...",
        "Installation wird vorbereitet...",
        "Preparazione dell’installazione...",
        "Preparando a instalação...",
        "Подготовка к установке...",
        "インストールの準備中...",
        "설치 준비 중...",
        "正在准备安装…",
    ]),
    ("copying", [
        "Copying files...",
        "Copiando archivos...",
        "Copie des fichiers...",
        "Dateien werden kopiert...",
        "Copia dei file...",
        "Copiando arquivos...",
        "Копирование файлов...",
        "ファイルをコピー中...",
        "파일 복사 중...",
        "正在复制文件…",
    ]),
    ("registering", [
        "Adding shortcuts and setup information...",
        "Añadiendo accesos directos y datos de instalación...",
        "Ajout des raccourcis et des données d’installation...",
        "Verknüpfungen und Installationsdaten werden hinzugefügt...",
        "Aggiunta di collegamenti e dati di installazione...",
        "Criando atalhos e adicionando dados da instalação...",
        "Добавление ярлыков и сведений об установке...",
        "ショートカットとインストール情報を追加中...",
        "바로 가기 및 설치 정보 추가 중...",
        "正在添加快捷方式和安装信息…",
    ]),
    ("details", [
        "Details",
        "Detalles",
        "Détails",
        "Details",
        "Dettagli",
        "Detalhes",
        "Подробности",
        "詳細",
        "자세히",
        "详细信息",
    ]),
    ("hideDetails", [
        "Hide details",
        "Ocultar detalles",
        "Masquer les détails",
        "Details ausblenden",
        "Nascondi dettagli",
        "Ocultar detalhes",
        "Скрыть подробности",
        "詳細を隠す",
        "세부 정보 숨기기",
        "隐藏详细信息",
    ]),
    ("copyCounts", [
        "Files: {0} of {1}. Data: {2} of {3}.",
        "Archivos: {0} de {1}. Datos: {2} de {3}.",
        "Fichiers : {0} sur {1}. Données : {2} sur {3}.",
        "Dateien: {0} von {1}. Daten: {2} von {3}.",
        "File: {0} di {1}. Dati: {2} di {3}.",
        "Arquivos: {0} de {1}. Dados: {2} de {3}.",
        "Файлы: {0} из {1}. Данные: {2} из {3}.",
        "ファイル: {0}/{1}。データ: {2}/{3}。",
        "파일: {0}/{1}. 데이터: {2}/{3}.",
        "文件：{0}/{1}。数据：{2}/{3}。",
    ]),
    ("processingFile", [
        "Processing {0}",
        "Procesando {0}",
        "Traitement de {0}",
        "{0} wird verarbeitet",
        "Elaborazione di {0}",
        "Processando {0}",
        "Обработка {0}",
        "{0} を処理中",
        "{0} 처리 중",
        "正在处理 {0}",
    ]),
    ("finishing", [
        "Finishing setup...", "Terminando la instalación...", "Finalisation...",
        "Einrichtung wird abgeschlossen...", "Completamento...", "Concluindo...",
        "Завершение установки...", "セットアップを完了しています...",
        "설치를 마무리하는 중...", "正在完成安装...",
    ]),
    ("cancel", [
        "Cancel", "Cancelar", "Annuler", "Abbrechen", "Annulla",
        "Cancelar", "Отмена", "キャンセル", "취소", "取消",
    ]),
    ("cancelling", [
        "Cancelling...", "Cancelando...", "Annulation...", "Wird abgebrochen...",
        "Annullamento...", "Cancelando...", "Отмена...", "キャンセルしています...",
        "취소하는 중...", "正在取消...",
    ]),
    ("launch", [
        "Launch now", "Abrir ahora", "Lancer", "Jetzt starten", "Avvia ora",
        "Abrir agora", "Запустить", "今すぐ起動", "지금 실행", "立即启动",
    ]),
    ("openFolder", [
        "Open install folder", "Abrir carpeta", "Ouvrir le dossier", "Ordner öffnen",
        "Apri cartella", "Abrir pasta", "Открыть папку", "フォルダーを開く",
        "폴더 열기", "打开安装文件夹",
    ]),
    ("viewLog", [
        "View log", "Ver registro", "Voir le journal", "Protokoll", "Vedi log",
        "Ver log", "Журнал", "ログを表示", "로그 보기", "查看日志",
    ]),
    ("copyLog", [
        "Copy log path", "Copiar ruta del registro", "Copier le chemin",
        "Protokollpfad kopieren", "Copia percorso log", "Copiar caminho do log",
        "Копировать путь", "ログのパスをコピー", "로그 경로 복사", "复制日志路径",
    ]),
    ("logCopied", [
        "Log path copied.", "Ruta del registro copiada.", "Chemin du journal copié.",
        "Protokollpfad kopiert.", "Percorso del log copiato.", "Caminho do log copiado.",
        "Путь к журналу скопирован.", "ログのパスをコピーしました。",
        "로그 경로를 복사했습니다.", "已复制日志路径。",
    ]),
    ("close", [
        "Close", "Cerrar", "Fermer", "Schließen", "Chiudi",
        "Fechar", "Закрыть", "閉じる", "닫기", "关闭",
    ]),
    ("complete", [
        "Installation complete.", "Instalación completada.", "Installation terminée.",
        "Installation abgeschlossen.", "Installazione completata.",
        "Instalação concluída.", "Установка завершена.", "インストールが完了しました。",
        "설치가 완료되었습니다.", "安装完成。",
    ]),
    ("installedTo", [
        "Installed to {0}", "Instalado en {0}", "Installé dans {0}", "Installiert in {0}",
        "Installato in {0}", "Instalado em {0}", "Установлено в {0}",
        "{0} にインストールしました", "{0}에 설치됨", "已安装到 {0}",
    ]),
    ("stepsFailed", [
        "Installed, but a setup step did not finish. See the log.",
        "Instalado, pero un paso no terminó. Consulte el registro.",
        "Installé, mais une étape n'a pas abouti. Voir le journal.",
        "Installiert, aber ein Schritt wurde nicht abgeschlossen. Siehe Protokoll.",
        "Installato, ma un passaggio non è terminato. Vedi il log.",
        "Instalado, mas uma etapa não terminou. Veja o log.",
        "Установлено, но один шаг не завершился. См. журнал.",
        "インストールしましたが、一部の手順が完了しませんでした。ログを確認してください。",
        "설치했지만 일부 단계가 완료되지 않았습니다. 로그를 확인하세요.",
        "已安装，但有一个步骤未完成。请查看日志。",
    ]),
    ("cancelled", [
        "Installation cancelled.", "Instalación cancelada.", "Installation annulée.",
        "Installation abgebrochen.", "Installazione annullata.", "Instalação cancelada.",
        "Установка отменена.", "インストールをキャンセルしました。",
        "설치가 취소되었습니다.", "安装已取消。",
    ]),
    ("removed", [
        "Files written by this run were removed.",
        "Se eliminaron los archivos escritos en este intento.",
        "Les fichiers écrits ont été supprimés.",
        "Die geschriebenen Dateien wurden entfernt.",
        "I file scritti sono stati rimossi.",
        "Os arquivos gravados foram removidos.",
        "Записанные файлы удалены.",
        "書き込まれたファイルは削除されました。",
        "기록된 파일을 삭제했습니다.",
        "已删除本次写入的文件。",
    ]),
    ("failed", [
        "Installation failed.", "La instalación falló.", "L'installation a échoué.",
        "Installation fehlgeschlagen.", "Installazione non riuscita.",
        "A instalação falhou.", "Ошибка установки.", "インストールに失敗しました。",
        "설치하지 못했습니다.", "安装失败。",
    ]),
    ("seeLog", [
        "See the session log for details.",
        "Consulte el registro para más detalles.",
        "Consultez le journal pour plus de détails.",
        "Details stehen im Protokoll.",
        "Vedi il log per i dettagli.",
        "Veja o log para detalhes.",
        "Подробности — в журнале.",
        "詳細はログを確認してください。",
        "자세한 내용은 로그를 확인하세요.",
        "详情请查看日志。",
    ]),
    ("overwrite", [
        "Overwrite", "Sobrescribir", "Écraser", "Überschreiben", "Sovrascrivi",
        "Substituir", "Перезаписать", "上書き", "덮어쓰기", "覆盖",
    ]),
    ("abort", [
        "Abort", "Cancelar", "Abandonner", "Abbrechen", "Interrompi",
        "Cancelar", "Прервать", "中止", "중단", "中止",
    ]),
    ("warnText", [
        "The folder\r\n{0}\r\nalready exists and was not created by this installer.\r\n\r\nOverwrite its contents with {1}? Files from a previous install of ours are replaced; unrelated files may be overwritten if names collide.",
        "La carpeta\r\n{0}\r\nya existe y no la creó este instalador.\r\n\r\n¿Sobrescribir su contenido con {1}? Los archivos de una instalación anterior se reemplazan; otros archivos pueden sobrescribirse si coinciden los nombres.",
        "Le dossier\r\n{0}\r\nexiste déjà et n'a pas été créé par ce programme d'installation.\r\n\r\nÉcraser son contenu avec {1} ? Les fichiers d'une installation précédente sont remplacés ; d'autres fichiers peuvent être écrasés si les noms coïncident.",
        "Der Ordner\r\n{0}\r\nexistiert bereits und wurde nicht von diesem Installer angelegt.\r\n\r\nInhalt mit {1} überschreiben? Dateien einer früheren Installation werden ersetzt; andere Dateien mit gleichem Namen können überschrieben werden.",
        "La cartella\r\n{0}\r\nesiste già e non è stata creata da questo programma di installazione.\r\n\r\nSovrascriverne il contenuto con {1}? I file di un'installazione precedente vengono sostituiti; altri file possono essere sovrascritti se i nomi coincidono.",
        "A pasta\r\n{0}\r\njá existe e não foi criada por este instalador.\r\n\r\nSubstituir o conteúdo por {1}? Arquivos de uma instalação anterior são substituídos; outros arquivos podem ser sobrescritos se os nomes coincidirem.",
        "Папка\r\n{0}\r\nуже существует и создана не этим установщиком.\r\n\r\nПерезаписать её содержимое файлами {1}? Файлы прошлой установки будут заменены; другие файлы с теми же именами могут быть перезаписаны.",
        "フォルダー\r\n{0}\r\nは既に存在し、このインストーラーが作成したものではありません。\r\n\r\n{1} で内容を上書きしますか? 以前のインストールのファイルは置き換えられ、同じ名前の他のファイルも上書きされる場合があります。",
        "폴더\r\n{0}\r\n이(가) 이미 있으며 이 설치 프로그램이 만든 것이 아닙니다.\r\n\r\n{1}(으)로 내용을 덮어쓸까요? 이전 설치 파일은 교체되며, 이름이 같은 다른 파일도 덮어쓸 수 있습니다.",
        "文件夹\r\n{0}\r\n已存在，且不是由此安装程序创建的。\r\n\r\n要用 {1} 覆盖其内容吗？之前安装的文件会被替换；同名的其他文件也可能被覆盖。",
    ]),
    ("downgradeText", [
        "A newer version is installed.\r\n\r\nInstalled: {0}\r\nThis installer: {1}\r\n\r\nInstall the older version anyway?",
        "Ya hay instalada una versión más reciente.\r\n\r\nInstalada: {0}\r\nEste instalador: {1}\r\n\r\n¿Instalar la versión anterior de todos modos?",
        "Une version plus récente est déjà installée.\r\n\r\nInstallée : {0}\r\nCe programme d'installation : {1}\r\n\r\nInstaller quand même la version plus ancienne ?",
        "Eine neuere Version ist bereits installiert.\r\n\r\nInstalliert: {0}\r\nDieser Installer: {1}\r\n\r\nDie ältere Version trotzdem installieren?",
        "È già installata una versione più recente.\r\n\r\nInstallata: {0}\r\nQuesto programma di installazione: {1}\r\n\r\nInstallare comunque la versione precedente?",
        "Uma versão mais recente já está instalada.\r\n\r\nInstalada: {0}\r\nEste instalador: {1}\r\n\r\nInstalar a versão mais antiga mesmo assim?",
        "Уже установлена более новая версия.\r\n\r\nУстановлена: {0}\r\nЭтот установщик: {1}\r\n\r\nВсё равно установить более старую версию?",
        "より新しいバージョンが既にインストールされています。\r\n\r\nインストール済み: {0}\r\nこのインストーラー: {1}\r\n\r\n古いバージョンをインストールしますか?",
        "더 최신 버전이 이미 설치되어 있습니다.\r\n\r\n설치됨: {0}\r\n이 설치 프로그램: {1}\r\n\r\n이전 버전을 설치할까요?",
        "已安装了更新的版本。\r\n\r\n已安装：{0}\r\n此安装程序：{1}\r\n\r\n仍要安装较旧的版本吗？",
    ]),
    ("installOlder", [
        "Install older version", "Instalar la versión anterior", "Installer la version plus ancienne", "Ältere Version installieren", "Installa la versione precedente",
        "Instalar a versão mais antiga", "Установить старую версию", "古いバージョンをインストール", "이전 버전 설치", "安装较旧版本",
    ]),
    ("needsBuild", [
        "This program needs Windows build {0} or newer (this machine: {1}).",
        "Este programa requiere Windows build {0} o posterior (este equipo: {1}).",
        "Ce programme nécessite Windows build {0} ou plus récent (cet ordinateur : {1}).",
        "Dieses Programm benötigt Windows-Build {0} oder neuer (dieser PC: {1}).",
        "Questo programma richiede Windows build {0} o successiva (questo PC: {1}).",
        "Este programa requer o Windows build {0} ou mais recente (este PC: {1}).",
        "Требуется Windows сборки {0} или новее (на этом ПК: {1}).",
        "このプログラムには Windows ビルド {0} 以降が必要です (この PC: {1})。",
        "이 프로그램은 Windows 빌드 {0} 이상이 필요합니다(이 PC: {1}).",
        "此程序需要 Windows 版本 {0} 或更高（本机：{1}）。",
    ]),
    ("noAdmin", [
        "Administrator permission was not granted, so the system-wide install cannot continue.",
        "No se concedió permiso de administrador; la instalación para todos no puede continuar.",
        "L'autorisation administrateur n'a pas été accordée ; l'installation pour tous ne peut pas continuer.",
        "Es wurden keine Administratorrechte erteilt, daher kann die Installation für alle nicht fortgesetzt werden.",
        "Autorizzazione di amministratore non concessa: l'installazione per tutti non può continuare.",
        "A permissão de administrador não foi concedida; a instalação para todos não pode continuar.",
        "Права администратора не предоставлены, установка для всех невозможна.",
        "管理者権限が許可されなかったため、すべてのユーザー向けのインストールを続行できません。",
        "관리자 권한이 허용되지 않아 모든 사용자용 설치를 계속할 수 없습니다.",
        "未获得管理员权限，无法继续为所有用户安装。",
    ]),
    ("running", [
        "{0} is running. Close it and continue?",
        "{0} se está ejecutando. ¿Cerrarlo y continuar?",
        "{0} est en cours d'exécution. Le fermer et continuer ?",
        "{0} wird gerade ausgeführt. Schließen und fortfahren?",
        "{0} è in esecuzione. Chiuderlo e continuare?",
        "O {0} está em execução. Fechá-lo e continuar?",
        "{0} запущен. Закрыть его и продолжить?",
        "{0} は実行中です。終了して続行しますか?",
        "{0}이(가) 실행 중입니다. 종료하고 계속할까요?",
        "{0} 正在运行。要关闭它并继续吗？",
    ]),
    ("notClosed", [
        "{0} could not be closed. Close it yourself, then try again.",
        "No se pudo cerrar {0}. Ciérrelo manualmente y vuelva a intentarlo.",
        "Impossible de fermer {0}. Fermez-le vous-même, puis réessayez.",
        "{0} konnte nicht beendet werden. Bitte selbst schließen und erneut versuchen.",
        "Impossibile chiudere {0}. Chiudilo manualmente e riprova.",
        "Não foi possível fechar o {0}. Feche-o e tente novamente.",
        "Не удалось закрыть {0}. Закройте его сами и повторите попытку.",
        "{0} を終了できませんでした。手動で終了してから、もう一度お試しください。",
        "{0}을(를) 종료하지 못했습니다. 직접 종료한 후 다시 시도하세요.",
        "无法关闭 {0}。请手动关闭后重试。",
    ]),
    ("uninstallTitle", [
        "Uninstall {0}", "Desinstalar {0}", "Désinstaller {0}", "{0} deinstallieren",
        "Disinstalla {0}", "Desinstalar o {0}", "Удаление {0}", "{0} のアンインストール",
        "{0} 제거", "卸载 {0}",
    ]),
    ("uninstallConfirm", [
        "Remove {0} from this PC?\r\n\r\nFolder: {1}\r\n\r\nIts shortcuts and its Apps & Features entry are removed too.",
        "¿Quitar {0} de este equipo?\r\n\r\nCarpeta: {1}\r\n\r\nTambién se quitan sus accesos directos y su entrada en Aplicaciones.",
        "Supprimer {0} de ce PC ?\r\n\r\nDossier : {1}\r\n\r\nSes raccourcis et son entrée dans Applications sont aussi supprimés.",
        "{0} von diesem PC entfernen?\r\n\r\nOrdner: {1}\r\n\r\nVerknüpfungen und der Eintrag unter „Apps“ werden ebenfalls entfernt.",
        "Rimuovere {0} da questo PC?\r\n\r\nCartella: {1}\r\n\r\nVengono rimossi anche i collegamenti e la voce in App.",
        "Remover o {0} deste PC?\r\n\r\nPasta: {1}\r\n\r\nOs atalhos e a entrada em Aplicativos também são removidos.",
        "Удалить {0} с этого компьютера?\r\n\r\nПапка: {1}\r\n\r\nЯрлыки и запись в разделе «Приложения» тоже будут удалены.",
        "{0} をこの PC から削除しますか?\r\n\r\nフォルダー: {1}\r\n\r\nショートカットと「アプリ」の項目も削除されます。",
        "이 PC에서 {0}을(를) 제거할까요?\r\n\r\n폴더: {1}\r\n\r\n바로 가기와 앱 목록 항목도 함께 제거됩니다.",
        "要从此电脑中删除 {0} 吗？\r\n\r\n文件夹：{1}\r\n\r\n其快捷方式和“应用”中的条目也会被删除。",
    ]),
    ("uninstallRecordUnavailable", [
        "Uninstall cannot find the list of installed files. No files were removed. Use Setup to repair the app, then try again.",
        "Desinstalar no puede encontrar la lista de archivos instalados. No se quitó ningún archivo. Repare la aplicación con el instalador y vuelva a intentarlo.",
        "La liste des fichiers installés est introuvable. Aucun fichier n’a été supprimé. Réparez l’application avec le programme d’installation, puis réessayez.",
        "Die Liste der installierten Dateien wurde nicht gefunden. Es wurden keine Dateien entfernt. Reparieren Sie die App mit Setup und versuchen Sie es erneut.",
        "L’elenco dei file installati non è disponibile. Nessun file è stato rimosso. Ripara l’app con il programma di installazione e riprova.",
        "A lista de arquivos instalados não está disponível. Nenhum arquivo foi removido. Repare o aplicativo com o instalador e tente novamente.",
        "Не удалось найти список установленных файлов. Файлы не удалены. Восстановите приложение с помощью установщика и повторите попытку.",
        "インストール済みファイルの一覧が見つかりません。ファイルは削除されていません。セットアップでアプリを修復してから、再試行してください。",
        "설치된 파일 목록을 찾을 수 없습니다. 삭제된 파일은 없습니다. 설치 관리자로 앱을 복구한 후 다시 시도하세요.",
        "找不到已安装文件的列表。未删除任何文件。请先使用安装程序修复应用，然后重试。",
    ]),
    ("uninstallKeepsFiles", [
        "Files that Setup did not install stay in place.",
        "Los archivos que no instaló el programa de instalación se conservan.",
        "Les fichiers non installés par le programme d’installation sont conservés.",
        "Dateien, die Setup nicht installiert hat, bleiben erhalten.",
        "I file non installati dal programma di installazione verranno conservati.",
        "Os arquivos que o instalador não instalou são mantidos.",
        "Файлы, которые не были установлены программой установки, сохраняются.",
        "セットアップでインストールしていないファイルはそのまま残ります。",
        "설치 관리자가 설치하지 않은 파일은 그대로 유지됩니다.",
        "安装程序未安装的文件会保留。",
    ]),
    ("removeData", [
        "Also delete {0}'s settings and downloaded files ({1})?\r\n\r\n{2}",
        "¿Eliminar también la configuración y los archivos descargados de {0} ({1})?\r\n\r\n{2}",
        "Supprimer aussi les paramètres et les fichiers téléchargés de {0} ({1}) ?\r\n\r\n{2}",
        "Auch die Einstellungen und heruntergeladenen Dateien von {0} löschen ({1})?\r\n\r\n{2}",
        "Eliminare anche le impostazioni e i file scaricati di {0} ({1})?\r\n\r\n{2}",
        "Excluir também as configurações e os arquivos baixados do {0} ({1})?\r\n\r\n{2}",
        "Удалить также настройки и загруженные файлы {0} ({1})?\r\n\r\n{2}",
        "{0} の設定とダウンロードしたファイルも削除しますか ({1})?\r\n\r\n{2}",
        "{0}의 설정과 다운로드한 파일도 삭제할까요({1})?\r\n\r\n{2}",
        "同时删除 {0} 的设置和下载的文件（{1}）吗？\r\n\r\n{2}",
    ]),
];
