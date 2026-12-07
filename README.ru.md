<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/spark-logo-white.png">
    <img src="docs/assets/spark-logo-dark.png" alt="SPARK" width="520">
  </picture>
</p>

<p align="center">
  <b>Модульный code-first игровой движок, созданный с нуля специально под разработку игр с помощью нейросетей.</b><br>
  Ядро на Rust + wgpu &middot; код игры на Luau &middot; нативные exe, без браузера.
</p>

<p align="center">
  <a href="https://github.com/AcelateOrg/Spark/actions/workflows/ci.yml"><img src="https://github.com/AcelateOrg/Spark/actions/workflows/ci.yml/badge.svg" alt="Build"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MPL--2.0-blue" alt="License: MPL-2.0"></a>
</p>

<p align="center">
  <a href="README.md">English</a> &middot; Русский
</p>

---
> Внимание: SPARK находится в активной разработке. Он имеет множество багов которые могут сломать вашу игру. Мы предоставляем движок "как-есть"

## Зачем

Современные модели уже умеют генерировать рабочие игры: лоу-поли визуал, спрайты, процедурный звук, игровую логику.
Но почти всегда — в связке HTML + JS / Three.js в браузере. А браузер для игр — сплошная боль:

- **Просадки и плохая оптимизация.** Заставить Three.js или Pixi работать без микрофризов на любом железе — ад.
- **Никаких нативных билдов.** Браузер заперт в песочнице: нет нормальных `.exe`, работы с памятью и прямого доступа к железу.
- **Проблемы с дистрибуцией.** Игру на HTML сложно упаковать для Steam или itch.io. Скидываешь билд другу —
  у одного лагает Chromium, у другого ломается рендер в Firefox.

**SPARK** решает это на корню: даёт ИИ нативную быструю среду исполнения с кодовой базой на **Luau** — языке,
который нейросети понимают и генерируют отлично. Главная цель: ИИ-агент сам собирает готовый проект —
от ассетов до геймплея, а ты получаешь нативное окно и один exe, который можно скинуть кому угодно.
Ну и, само собой, писать игры руками никто не запрещает.

SPARK не пытается тягаться с Unity, Unreal Engine или Godot. У него другая задача: быть лучшей платформой
для игр, которые пишет ИИ.

## Сделан под ИИ-агентов

- **Маленький прямолинейный API, один способ сделать вещь.** [docs/AI_GUIDE.md](docs/AI_GUIDE.md) — короткое начало для модели
  с рабочим циклом. [Руководство по API](docs/SPARK_API.md) описывает подсистемы, а [рецепты](docs/GAME_RECIPES.md) показывают готовые примеры.
- **Документация живёт в каждом проекте.** `spark new` кладёт в папку игры `AGENTS.md` и справку по API именно
  этой версии движка — любой агент (Claude Code, Codex, Cursor, ...) сразу знает правила игры.
- **Агент видит, что наделал.** Headless-запуск рендерит кадры в PNG и выгружает сцену текстом
  (`--headless --frames N --screenshot shot.png --dump-scene`) — без окна и без человека.
- **Ошибки сразу говорят, как чинить.** Неизвестные ключи, опции и имена падают с `file:line`, списком допустимых
  значений и подсказкой. Headless-запуск с ошибкой завершается с кодом 1.
- **Горячая перезагрузка.** Сохранил модуль или шейдер — он подменяется в запущенной игре; сохранение `main.luau` перезапускает игру.
- **Сценарные тесты.** `spark test` проигрывает игру headless со скриптовым вводом (`test.tap`, `test.wait`,
  `test.find`, снимки мира) — агент доказывает баг и его исправление, а не гадает.
- **Код или сцены.** Игра может быть целиком кодом или держать уровни в текстовых файлах (`.scene`, `.prefab`), которые одинаково читают
  и пишут агент, git и [Spark Editor](#spark-editor).

## Возможности

| Модуль | Что умеет |
|---|---|
| **Render** | wgpu (Vulkan / DirectX 12 / Metal / запасной OpenGL). 3D-меши и примитивы, модели glTF 2.0 со скелетом и анимациями, солнце / точечные и прожекторные источники света, PBR-материалы по желанию (metallic / roughness, карты нормалей, свечение), LOD мешей, небо (градиент или кубмапа) с освещением от неба (IBL), туман, HDR-сцена, встроенные пост-эффекты (bloom, тонмаппинг, SSAO, глубина резкости, motion blur, цветокоррекция, FXAA, виньетка, зерно, хроматическая аберрация; по умолчанию выключены), свои WGSL-шейдеры поверхностей и пост-процессинга с горячей перезагрузкой ([docs/SPARK_SHADERS.md](docs/SPARK_SHADERS.md)), низкое внутреннее разрешение для слабых ПК |
| **2D** | immediate-mode отрисовка: спрайты и спрайт-листы, текст любым TTF/OTF-шрифтом, фигуры, трансформации, слои UI и сцены, immediate-mode UI-виджеты (кнопки, слайдеры, чекбоксы, панели, прогресс-бары) |
| **Script** | рантайм Luau с горячей перезагрузкой, модули (`require`), таймеры, задачи-корутины с `wait`, твины |
| **Input** | полная клавиатура (пунктуация, numpad, F1-F24), ввод текста с IME, автоповтор, мышь с боковыми кнопками и захватом для FPS, геймпады с горячим подключением |
| **Audio** | wav / ogg / mp3 / flac, 3D-звук, фейды, шины микширования (music / sfx / ui ...), многослойная музыка |
| **Events** | события с приоритетами, одноразовые подписчики, события объектов, отложенные события, столкновения |
| **Physics** | rapier3d: динамические / кинематические / статические тела, слои столкновений, соединения, контроллер персонажа, рейкасты, запросы перекрытия и протягивания формы, события столкновений, пикинг по отрисованным мешам, навигация (сетка проходимости, пути, агенты) |
| **Ship** | `spark build` упаковывает игру в **один exe** (+ zip). Сохранения, полноэкранный режим, иконка окна, сплэш |
| **Tools** | `spark check` (headless-отчёт об ошибках, `--json`), `spark test` (сценарные тесты со снимками), `spark new --template 3d\|2d\|empty\|scene\|platformer\|topdown\|puzzle\|fps\|multiplayer\|app`, `spark screenshot / inspect / golden / bench`, `spark mcp` (инструменты для ИИ-агентов), `spark docs`, [Spark Editor](#spark-editor), Discord Rich Presence |

## Установка

Скачай архив для своей системы и файл `.sha256` из того же
[релиза на GitHub](https://github.com/AcelateOrg/Spark/releases). На Windows проверь ZIP в PowerShell:

```powershell
Get-FileHash .\spark-windows-x64.zip -Algorithm SHA256
```

Сравни результат с первым полем в `spark-windows-x64.zip.sha256`. Если контрольной суммы нет или она отличается,
не устанавливай архив. На Linux используй `sha256sum <архив>`, на macOS — `shasum -a 256 <архив>`.

Распакуй архив, например в `%LOCALAPPDATA%\Spark\bin` на Windows или `~/.local/bin` на Linux и macOS.
Оставь `spark` и `spark-editor` рядом (на Windows оба с расширением `.exe`) и добавь папку в свой `PATH`.

В предварительной версии `spark update` отключён. Для обновления проверь и распакуй новый архив в отдельную
папку, затем поменяй `PATH`. Так прежняя версия останется доступной. Контрольная сумма выявляет повреждение
архива, но не подмену релиза. Бинарники не подписаны, поэтому система может предупредить о неизвестном издателе.

Открой новый терминал:

```
spark new mygame          # рабочая игра в рекомендуемой структуре (--template 3d|2d|empty)
spark mygame              # запуск; правишь любой файл — игра перезагружается
spark check mygame        # найти ошибки в скриптах без окна (CI / ИИ-агенты; --json)
spark test mygame         # сценарные тесты tests/*.luau, headless
spark build mygame        # dist/mygame(.exe) — один файл, всё внутри
spark editor              # открыть Spark Editor
```

О работе в редакторе см. [Spark Editor](#spark-editor).

### Платформы

| ОС | Готовый релиз | Графика | Примечания |
|---|---|---|---|
| Windows 10/11 x64 | `spark-windows-x64.zip` | DirectX 12 / Vulkan | сборки для игроков без окна консоли |
| Linux x64 (X11 и Wayland) | `spark-linux-x64.tar.gz` | Vulkan (запасной OpenGL) | нужны ALSA и libudev (есть в десктопных дистрибутивах) |
| macOS 11+ Apple Silicon | `spark-macos-arm64.tar.gz` | Metal | `spark build --app` дополнительно делает `.app` |
| остальные (Linux arm64, Intel Mac, ...) | - | | сборка из исходников |

`spark build` собирает исполняемый файл для той ОС, на которой запущен: `Name.exe` + `Name.zip` на Windows, `Name`
(с флагом исполнения) + `Name.tar.gz` на Linux, `Name` + `Name.zip` (и по желанию `Name.app`) на macOS. Чтобы выпустить
игру на все три системы, запусти `spark build` на каждой (или в CI). CI гоняет desktop-гейт на каждый пуш, а релизный
workflow публикует только прошедшие его артефакты; приёмка Linux и macOS отдельно отслеживается в
[docs/dev/STATUS.md](docs/dev/STATUS.md).

### Сборка из исходников

Для движка и команды `spark` нужен [Rust](https://rustup.rs) 1.89+ (для Spark Editor — 1.95+, см. ниже).
На Linux ещё dev-пакеты для звука, геймпадов и клавиатуры, плюс инструменты headless-проверки:

```sh
sudo apt install libasound2-dev libudev-dev libxkbcommon-dev libdbus-1-dev pkg-config mesa-vulkan-drivers xvfb xauth   # Debian / Ubuntu
sudo dnf install alsa-lib-devel systemd-devel libxkbcommon-devel dbus-devel mesa-vulkan-drivers xorg-x11-server-Xvfb   # Fedora
```

```
git clone https://github.com/AcelateOrg/Spark.git
cd Spark
cargo build --release -p spark-cli
target/release/spark new mygame
```

## Spark Editor

Необязательное десктопное приложение для работы над игрой (egui).

![Редактор сцен](docs/assets/scene-editor.png)

- редактор сцен `.scene` / `.prefab`: иерархия, гизмо, инспектор, префабы с переопределениями, отмена, черновики после сбоя; правки
  доходят до запущенной игры ([crates/spark-editor/README.md](crates/spark-editor/README.md))
- менеджер проектов (недавние проекты, новая игра из шаблона, открыть папку), интерфейс на русском и английском
- стыкуемые панели: проводник, редактор кода с подсветкой Luau, консоль, проблемы (`spark check`), отладчик,
  дерево сцены и вьюпорт, который рисует игру на GPU редактора (свободная камера, Play / Pause / Step / Stop)
- предпросмотр картинок (зум, перемещение, пипетка), звуков (форма волны, воспроизведение) и моделей glTF (орбитальный вид, анимации)
- F5 запускает игру в отдельном процессе — ровно так, как её получат игроки; живая связь (`spark-devtools`, TCP на localhost)
  показывает статистику и сцену запущенной игры, умеет ставить на паузу, шагать и перезагружать

Это отдельная программа рядом с `spark` (в релизных архивах она есть): `spark editor [path/to/game]` её запускает.
Чтобы собрать из исходников, нужен Rust 1.95+:

```
cargo build --release -p spark-cli -p spark-editor
target/release/spark editor mygame
```

## Быстрый старт

Минимальная игра (`main.luau`):

```lua
local cube

function start()
    spawn(Mesh.plane(20), "green")
    cube = spawn(Mesh.cube(), "orange", { position = vec3(0, 0.5, 0) })
end

function update(dt)
    local speed = if input.down("space") or input.pad_down("a") then 4 else 1
    cube:rotate_y(dt * speed)
end
```

Примеры в репозитории:

```
target/release/spark examples/showcase/playground        # 3D: физика, свои шейдеры
cargo run -p hello                        # то же самое на чистом Rust
```

## Как работать с ИИ-агентом

1. `spark new mygame` и открыть папку в своём агенте.
2. Описать игру. Агент начинает с `AGENTS.md` и короткого руководства внутри папки игры, затем ищет нужный API.
   См. [оглавление документации](docs/README.md). Инструменты по MCP: `spark mcp`.
3. Он сам проверяет себя: `spark check . --json` (ошибки как `file:line`), `spark test .` (сценарные тесты: сначала
   воспроизвести баг, потом чинить) и `spark . --headless --frames 120 --screenshot shot.png` — и смотрит на картинку.
   Редакторы с luau-lsp проверяют типы по `docs/spark.d.luau`.
4. Ты играешь через `spark .` — сохранение перезагружает игру.
5. `spark build .` — и у тебя один `.exe`, который можно скинуть друзьям или залить на itch.io.

После обновления движка `spark docs mygame` обновит справку по API внутри игры.

## Командная строка

```
spark path/to/game [флаги]          запустить игру (папка с main.luau)
spark editor [path/to/game]          открыть Spark Editor (отдельная программа, см. выше)
spark new path/to/game [--template 3d|2d|empty|scene|platformer|topdown|puzzle|fps|multiplayer|app]   новая игра: main.luau, src/, assets/, game.toml, AGENTS.md, docs/
spark docs path/to/game              обновить docs/ (справка по API, spark.d.luau) и AGENTS.md
spark check path/to/game [--frames N] [--json] [--types]   проверка ошибок без окна и GPU; код выхода 1 при ошибках
spark test path/to/game [NAME...] [--update] [--json] [--max-time SECONDS]   сценарные тесты (tests/*.luau)
spark api search <слово> | show <имя> | list      поиск по API
spark screenshot | inspect | golden | bench path/to/game   снимок, сцена, сравнение, время кадра (всё без окна)
spark diagnose path/to/game           почему объект невидим, стоит или сломан (коды SPK-, код выхода 1 при ошибках)
spark diff a.png b.png               сравнить две картинки
spark migrate <путь>...              привести файлы .scene / .prefab к текущему формату
spark doctor [path/to/game]          проверить машину и документацию игры
spark mcp                            сервер Model Context Protocol (stdio)
spark licenses                       лицензии сторонних библиотек
spark build path/to/game [--out DIR] [--loose] [--no-zip] [--app]
spark update [VERSION]               отключено в предварительной версии; установи релиз вручную
spark --version
```

`spark = "1.0"` в `game.toml` игры — версия движка, под которую она сделана; при другой мажорной версии
или если движок старше, чем просит игра, движок предупредит и подскажет, что делать.

Флаги любой игры: `--headless`, `--frames N`, `--screenshot PATH`, `--screenshot-every N`, `--dump-scene`,
`--dump-scene-json PATH`, `--input FILE`, `--timeout S`, `--size WxH`, `--fixed-dt S`, `--max-fps N`, `--mute`, `--seed N`,
`--no-vsync`, `--splash` / `--no-splash`, `--fullscreen`, `--windowed`, `--devtools ADDR` (ставит Spark Editor),
`--help`.
В окне: F1 — отладочный оверлей, F12 — скриншот, F11 / Alt+Enter — полный экран. Переменные окружения: `RUST_LOG=debug`, `WGPU_BACKEND=dx12|vulkan|metal|gl`.

## Архитектура

| Крейт | Роль |
|---|---|
| `spark` | фасад: `App`, prelude, реэкспорты — его подключать из Rust |
| `spark-core` | данные мира без GPU: сцена, ассеты, материалы, небо, состояние UI-виджетов, ввод, время, события, планировщик, очередь звука, виртуальная файловая система, WGSL-прелюдии шейдеров |
| `spark-render` | рендер на wgpu: шейдеры поверхностей и пост-процесса, PBR, небо, встроенные пост-эффекты, 2D-канва, окно и headless, скриншоты. Модули: `renderer` (API, поверхность, восстановление), `init`, `assets`, `scene`, `lighting` (тени), `scene_target`, `post`, `canvas`, `shaders`, `capture` |
| `spark-window` | окно и ввод через winit, геймпады (gilrs) |
| `spark-audio` | звук на kira |
| `spark-physics` | физика на rapier3d |
| `spark-script` | Luau API, модули, горячая перезагрузка (`ScriptGame`), рантайм сценарных тестов `spark test` |
| `spark-scene` | файлы `.scene` / `.prefab`: чтение, каноническая запись, префабы с переопределениями, миграции |
| `spark-reflect`, `spark-reflect-derive` | реестр типов: на нём построены инспектор, файлы сцен, команды и генерируемая документация |
| `spark-api` | реестр Luau API: читает `docs/spark.d.luau`, генерирует справку, `api.json`, `llms.txt`, поиск |
| `spark-discord` | Discord Rich Presence через локальный IPC в отдельном потоке (опциональная фича `discord` у `spark-script`, включена по умолчанию) |
| `spark-project` | проекты игр, общие для CLI и редактора: манифест `game.toml`, определение «это игра Spark?», шаблоны `spark new` и документация, которая кладётся в каждую игру |
| `spark-devtools` | живая связь запущенной игры со Spark Editor: JSON-строки по TCP на localhost, версионируемый протокол |
| `spark-editor` | Spark Editor, исполняемый файл `spark-editor` (egui / eframe; Rust 1.95+) |
| `spark-cli` | исполняемый файл `spark`: всё из раздела «Командная строка» и MCP-сервер |

Подробнее: [docs/dev/ARCHITECTURE.md](docs/dev/ARCHITECTURE.md). Планы и известные проблемы: [docs/dev/](docs/dev/README.md).

Соглашения: Y вверх, правая система координат, 1 единица = 1 метр, объекты смотрят вдоль -Z, радианы (FOV в градусах),
цвета в sRGB.

## Статус

Ранняя версия (0.1). Целевая платформа desktop preview — Windows 10/11 x64. Linux (X11 / Wayland) и macOS
ожидают приёмки на этих платформах (см. [docs/dev/STATUS.md](docs/dev/STATUS.md)). API ещё может меняться между версиями — `spark docs` держит документацию
игры в актуальном состоянии, [CHANGELOG.md](CHANGELOG.md) перечисляет изменения, а `spark check` предупреждает о несовпадении версий.

## Лицензия

[Mozilla Public License 2.0](LICENSE). Spark можно использовать в любых проектах, включая закрытые и коммерческие
игры; изменения в файлах самого движка должны оставаться открытыми под MPL. Код и ассеты твоей игры остаются твоими.

Встроенный шрифт: Noto Sans, [SIL Open Font License](crates/spark-core/assets/fonts/OFL.txt).

Уведомления о сторонних лицензиях лежат в [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md); они поставляются с релизами и с каждым результатом `spark build`; `spark licenses` и `игра --licenses` выводят их. Происхождение ассетов: [ASSETS.md](ASSETS.md).

---

<p align="center">Developed by <b>Acelate</b>, specially for AI &middot; <a href="https://acelate.com/spark">acelate.com/spark</a></p>
