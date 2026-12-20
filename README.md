# DiskPulse

[![Windows x64](https://img.shields.io/badge/platform-Windows%20x64-0078D6?logo=windows&logoColor=white)](https://github.com/des1nk/DiskPulse/releases)
[![Rust](https://img.shields.io/badge/built%20with-Rust-orange?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Portable](https://img.shields.io/badge/portable-~4.3%20MB%20single%20exe-38C986)](https://github.com/des1nk/DiskPulse/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**DiskPulse** — сверхбыстрый портативный анализатор дискового пространства для Windows на **Rust** (в духе WizTree, TreeSize и SpaceSniffer) с live-визуализацией растущих плиток, прямым чтением NTFS `$MFT` и поддержкой анализа удалённых ПК внутри Windows-домена.

> **Скачать готовый портативный файл (без установки):** перейдите в раздел [**Releases**](https://github.com/des1nk/DiskPulse/releases/latest) и скачайте `DiskPulse.exe` (~4.3 МБ).

---

## Ключевые возможности

### Двойной высокоскоростной движок сканирования
- **NTFS `$MFT` Direct** (`src/scanner/mft.rs`) — прямое последовательное чтение таблицы NTFS `$MFT` блоками по 4 МБ с поддержкой фрагментированных `Data Runs`, `$ATTRIBUTE_LIST`, USA-fixup, разреженных/сжатых файлов и метаданных NTFS (активируется при запуске от имени администратора или кнопкой **`⚡ MFT (Админ)`** прямо из интерфейса).
- **Win32 Parallel (`FindFirstFileExW` + `FIND_FIRST_EX_LARGE_FETCH`)** (`src/scanner/win32_walk.rs`) — многопоточный work-stealing сканер (`crossbeam-deque`) с поддержкой длинных путей (`\\?\`, `\\?\UNC\`), защитой от зацикливания на reparse points / junctions и корректным учётом облачных плейсхолдеров OneDrive (`0 Б на диске`).

### Live-режим с интерактивным углублением
- **Живое разрастание плиток**: во время сканирования полотно не блокируется — плитки и левое дерево папок динамически растут и плавно перестраиваются в реальном времени.
- **Клики во время сканирования**: можно сразу проваливаться до 5 уровней вглубь, переходить по хлебным крошкам, пользоваться историей `← / → / ↑` и контекстным меню, не дожидаясь окончания обхода. По завершении сканирования программа бесшовно сохраняет текущую открытую папку.

### Анализ удалённых ПК внутри Windows-домена
- Подключение по SMB к административным дискам (`\\COMPUTER\C$`, `D$`, `E$`) и сетевым папкам без установки агентов на удалённой машине.
- Встроенный поиск доступных дисков и шар удалённого ПК (**`NetShareEnum`**) и обзор компьютеров домена (**`NetServerEnum`**).
- Поддержка доменного **SSO (Kerberos / NTLM)** по умолчанию + опциональный ручной ввод `DOMAIN\User` и пароля (**`WNetAddConnection2W`**, пароли не сохраняются на диск) + кнопка сброса SMB-сессии.

### Визуализация, аналитика и умная очистка
- **Вложенная плиточная карта (Squarified Cushion Treemap)** с предпросмотром подпапок (регулируемая глубина `1x / 2x / 3x`), плавной анимацией углубления (`ZoomTransition`), подсветкой при наведении, подробной всплывающей карточкой и переключаемыми заштрихованными блоками **«Свободное место»** и **«Система / Недоступно»** на корне тома.
- **Кольцевая диаграмма (Sunburst)** в стиле DaisyDisk (также с поддержкой блоков свободного и системного пространства).
- **Умная вкладка «✦ Очистка»** (`src/model/cleanup.rs`, `src/ui/cleanup_view.rs`) — мгновенно (без двойного подсчёта) находит безопасный мусор, кэши разработки и забытые образы с подсчётом освобождаемых ГБ по трём уровням риска:
  - **Безопасно**: `Windows\Temp`, `AppData\Local\Temp`, кэш `Windows Update` (`SoftwareDistribution\Download`), дампы `.dmp`, логи `WER`/`CBS`, кэши браузеров (Chrome, Edge, Yandex, Brave, Firefox) и шейдеров GPU.
  - **Кэши разработки**: `node_modules`, `.gradle\caches`, `.nuget\packages`, `.cargo\registry`, Rust `target/`, кэши `pip` / `uv` / `npm` / `pnpm` / `yarn` / `Playwright` / IDE.
  - **ВМ, образы и ИИ**: образы Android Emulator (AVD / `system-images`), виртуальные диски Docker/WSL (`.vhdx`), локальные модели ИИ (`.ollama`, `.lmstudio`, HuggingFace), `hiberfil.sys`, `Windows.old`.
- **Синхронизированное дерево папок** с виртуализированным скроллом, полосами долей и глубоким поиском по имени или маске (`*.iso`, `node_modules`).
- **Экран «Топ файлов» и «Топ расширений»**, интерактивная цветовая шкала категорий (клик подсвечивает файлы выбранной категории на карте), переключение **«Размер» ↔ «На диске»**, экспорт отчёта в **CSV** (UTF-8 с BOM для Excel), тёмная и светлая темы.
- **Нативная интеграция с Windows**: вшитая многоразмерная PE-иконка `.ico` и метаданные версии в сам `DiskPulse.exe` (`build.rs`), нативное выделение файла в Проводнике (`SHOpenFolderAndSelectItems`), «Открыть в терминале», «Копировать путь», «Свойства Windows» и безопасное перемещение в Корзину (`SHFileOperationW` + `FOF_ALLOWUNDO`).

---

## Оптимизация и портативность

| Параметр | Значение |
|---|---|
| Размер портативного `.exe` | **~4.3 МБ** (один файл, 0 внешних DLL) |
| Системные зависимости | Только встроенные DLL Windows 10/11 (не нужны VC++ Redist, .NET, WebView2) |
| Память на 1 узел дерева | **48 байт** (плоская Arena `Vec<Node>` + единый UTF-8 пул имён без heap-фрагментации) |
| Скорость Win32 Parallel (NVMe) | **~200 000 – 365 000 объектов/с** (837K файлов + 209K папок = 308 ГБ за ~3.8 с) |
| Нагрузка CPU в простое | **0%** (реактивная перерисовка GPU через `egui` / `glow`) |

---

## Горячие клавиши и аргументы CLI

- `Клик по папке` — плавное углубление в папку (работает и во время live-сканирования)
- `Двойной клик по файлу` — показать файл в Проводнике Windows
- `ПКМ` — контекстное меню (детализация, Проводник, терминал, копирование пути, свойства, Корзина)
- `Backspace` / `Alt+←` / боковая кнопка мыши — назад / на уровень выше
- `Alt+→` — вперёд по истории
- `F5` — пересканировать текущий источник
- `Esc` — сбросить фильтр или закрыть диалог

Запуск с целевым путём из командной строки:
```powershell
.\DiskPulse.exe "C:\"
.\DiskPulse.exe "C:\Program Files"
.\DiskPulse.exe "\\WS-OFFICE01\C$"
```

---

## Архитектура проекта

```text
build.rs                     # Чистый Rust-генератор multi-res .ico + PE .rsrc (иконка и версия .exe)
src/
├── main.rs                  # Точка входа, параметры окна, процедурная иконка
├── model/
│   ├── arena.rs             # Плоская Arena (Node = 48B), виртуальные блоки тома, агрегация, поиск, CSV
│   ├── cleanup.rs           # Умный анализатор очистки (Temp, кэши, node_modules, .gradle, AVD/WSL/LLM)
│   └── format.rs            # Форматирование размеров, счётчиков, времени и скорости
├── scanner/
│   ├── mft.rs               # Прямой парсер NTFS $MFT (Data Runs, $ATTRIBUTE_LIST, USA fixup)
│   ├── win32_walk.rs        # Параллельный work-stealing Win32/SMB сканер (LargeFetch)
│   ├── live.rs              # Потоковый LivePreview со стабильными ID узлов (глубина до 5)
│   ├── remote.rs            # Доменная сеть: NetShareEnum, NetServerEnum, WNet, GetDiskFreeSpaceEx
│   └── shell.rs             # UAC, SHOpenFolderAndSelectItems, Корзина, Свойства, RAM-телеметрия
├── viz/
│   ├── treemap.rs           # Вложенный Squarified Treemap с кэшированием и блоками Free/System
│   ├── sunburst.rs          # Концентрическая диаграмма Sunburst
│   ├── motion.rs            # ZoomTransition, HoverTracker, LiveTileMorph
│   └── palette.rs           # Тёмная/светлая темы и семантическая палитра категорий файлов
└── ui/
    ├── mod.rs               # DiskPulseApp, панели, навигация, live-стриминг
    ├── widgets.rs           # Векторные иконки и выровненные кнопки тулбара
    ├── treemap_view.rs      # GPU-рендер Treemap, заштрихованные блоки тома, всплывающая карточка
    ├── sunburst_view.rs     # GPU-рендер Sunburst и интерактивный центр
    ├── cleanup_view.rs      # Вкладка «✦ Очистка» с фильтрами безопасности и действиями
    ├── tree_panel.rs        # Виртуализированное дерево папок + мгновенный поиск
    ├── analytics_bar.rs     # Шкала категорий + Топ-150 файлов + Топ расширений
    ├── remote_modal.rs      # Диалог подключения к удалённому ПК в домене
    └── fonts.rs             # Загрузка системных шрифтов Windows (Segoe UI / Symbol / Mono)
```

---

## Сборка из исходников

### Вариант 1: Автоматический скрипт (Windows PowerShell)
Работает и с установленным Visual Studio (MSVC), и без него (автоматически использует встроенный LLVM-линкер `rust-lld` и `x86_64-pc-windows-gnullvm`):
```powershell
.\build.ps1
```
Готовый файл появится в `dist\DiskPulse.exe`.

### Вариант 2: Стандартный Cargo (MSVC)
```powershell
cargo test
cargo build --release
```

---

## Лицензия

Распространяется под лицензией [MIT](LICENSE).
