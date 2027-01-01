# Loop4Win (نسخة Rust)

**اللغات:** [English](README.md) | [简体中文](README.zh-Hans.md) | [繁體中文](README.zh-Hant.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | [Deutsch](README.de.md) | [Français](README.fr.md) | [Español](README.es.md) | [Italiano](README.it.md) | [Português (Brasil)](README.pt-BR.md) | [Русский](README.ru.md) | [Polski](README.pl.md) | [Nederlands (België)](README.nl-BE.md) | **العربية**

منفذ ويندوز لمشروع [MrKai77/Loop](https://github.com/MrKai77/Loop) مكتوب بلغة Rust.
إدارة النوافذ بأناقة: اضغط مفتاح التشغيل باستمرار، حرّك الفأرة، رتّب النوافذ.
**المستودع:** <https://github.com/exrun/Loop4Win> · **الإصدارات:** <https://github.com/exrun/Loop4Win/releases>

> **الإسناد إلى المشروع الأصلي / مصدر GPL.** إنّ Loop4Win إعادة تنفيذ مستقلة
> لـ [MrKai77/Loop](https://github.com/MrKai77/Loop) (macOS، GPL-3.0) على ويندوز؛
> ولا يشارك أي شيفرة مع الأصل المكتوب بـ Swift. المشروع الأصلي مرخّص تحت
> GPL-3.0، وهذه النسخة تُنشر أيضًا تحت **GPL-3.0-only** (انظر `LICENSE`).
> والشيفرة المصدرية المقابلة لكل إصدار هي المستودع الذي يأتي فيه هذا الملف README.

## الميزات

- **قائمة شعاعية + إجراءات النوافذ** — اضغط مفتاح التشغيل باستمرار (الافتراضي `RAlt`)،
  وحرّك الفأرة نحو أحد الاتجاهات أو خانة شعاعية محفوظة، ثم أفلِت: أنصاف، وأرباع،
  وأثلاث، وتكبير، وتوسيط، وتغيير الحجم/التدوير، وإطارات مخصّصة، وتخزين جانبي،
  والشاشة التالية/السابقة، والمزيد.
- **طبقة المعاينة** — بطاقة معاينة مسطّحة شبه شفافة بإطار صلب بلون التمييز،
  مع إعدادات الحشو ونصف قطر الزوايا والإطار، ودعم الشاشات المتعددة وإدراك DPI لكل شاشة.
- **اختصارات لوحة المفاتيح والإيماءات والأتمتة** — اختصارات قابلة للتخصيص، وإيماءات شريط
  العنوان، ووضع التدوير، ومخطط عناوين `loop://`، وواجهة برمجة أتمتة عبر الأنبوب المسمّى،
  وواجهة سطر أوامر (`loop.exe`).
- **واجهة الإعدادات** — نافذة إعدادات بثمانية تبويبات وبتصميم مسطّح محدَّث بصريًا مع حفظ
  فوري (`%APPDATA%\Loop4Win\settings.json`)، وعلامة مدار Loop وأيقونات تنقّل بصيغة SVG،
  وبطاقات مجمّعة، ومعاينات حيّة للقائمة الشعاعية/المعاينة، وسمة ويندوز الفاتحة/الداكنة،
  والتحقّق والتحذيرات، إضافةً إلى معالج تهيئة أول تشغيل. لغات الواجهة: اتبع ويندوز أو اختر
  إحدى 14 لغة في الإعدادات ← حول (الإعداد `language`؛ الصينية المبسطة/التقليدية والإنجليزية
  مدقّقة يدويًا بالكامل؛ والجداول الأخرى مشتقّة من macOS).
- **لون تمييز قابل للتخصيص** — يتبع `accentColorMode` لون التخصيص في ويندوز (`system`)
  أو يستخدم أحد 7 ألوان مخصّصة صلبة
  (`red/orange/yellow/green/cyan/blue/purple`، `customAccentColor`)؛ ويقود عناصر التحكّم
  والقطاعات المحدّدة وإطار المعاينة والمعاينات الحيّة وأيقونة Loop أثناء التشغيل.
- **طبقات تراكب مسطّحة** — حلقة شعاعية محايدة ونظيفة مع فواصل بين القطاعات، وقطاع محدّد
  بلون تمييز صلب، ورموز إجرائية هندسية لكل إجراء، وقرص مركزي مسطّح؛ وبطاقة معاينة بإطار
  صلب بلون التمييز وتعبئة مسطّحة؛ بلا ضباب أو ظلال ثقيلة أو تدرّجات. ولا تزال منزلقات
  نصف قطر الزوايا/السماكة ووضع التباين العالي تعمل.
- **أيقونة الصينية، والتشغيل التلقائي، والتخزين الجانبي، والالتقاط التلقائي للنوافذ**،
  وتأخير تشغيل قابل للتخصيص، والتطبيقات المستثناة والمزيد — نموذج `settings.json`
  الكامل الخاص بالتطبيق الأصلي.
- **تحديث ذاتي دون رفع الصلاحيات** — فحص GitHub Releases (`updatesEnabled`،
  `automaticallyUpdate`، `includeDevelopmentVersions`)، والتحقّق من `sha256:`،
  واستبدال ذاتي على مراحل تحت `%APPDATA%\Loop4Win\updates` (بدون مساعد إداري).

## التثبيت (ملف exe للمثبّت أو أرشيف الإصدار)

نزّل `Loop4WinSetup-<version>.exe` أو `Loop4Win-<version>.zip` من [صفحة الإصدارات](https://github.com/exrun/Loop4Win/releases) ثم اتبع أحد الخيارين:

1. شغّل `Loop4WinSetup-<version>.exe` — مثبّت GUI بملف واحد. يثبّت البرنامج في
   `%LOCALAPPDATA%\Programs\Loop4Win` (يُنشأ تلقائيًا؛ و`<user>` هو دائمًا الحساب
   الحالي)، وينشئ اختصار قائمة ابدأ، ويتيح لك اختيار خيارات PATH و`loop://`
   والتشغيل بعد التثبيت.
2. فُكّ ضغط `Loop4Win-<version>.zip` ثم شغّل:

```powershell
pwsh -NoProfile -File install.ps1                    # يثبّت في %LOCALAPPDATA%\Programs\Loop4Win + اختصار في قائمة ابدأ
pwsh -NoProfile -File install.ps1 -AddToPath         # يضيف أيضًا %LOCALAPPDATA%\Programs\Loop4Win (loop.exe) إلى PATH الخاص بالمستخدم
pwsh -NoProfile -File install.ps1 -RegisterProtocol  # يسجّل أيضًا عناوين URL من نوع loop://
```

بنية المجلدات بعد التثبيت:

```
%LOCALAPPDATA%\Programs\Loop4Win\   Loop4Win.exe, loop.exe, assets\icon.ico, README.txt,
│                               LICENSE, install.ps1, uninstall.ps1
%APPDATA%\Loop4Win\                 settings.json, ui-state.json, stash-state.json
%APPDATA%\Loop4Win\logs\            ملفات loop*.log اليومية
%APPDATA%\Loop4Win\updates\         التحديثات الذاتية المجهّزة على مراحل
```

يضبط المثبّت الشجرتين على مستوى تكامل Medium (مع التوريث) حتى يتمكّن البرنامج دائمًا من
حفظ إعداداته على أي حساب ويندوز؛ ولا تُستبدل ملفات `settings.json` الموجودة أبدًا.
و`Loop4Win.exe` تطبيق من النظام الفرعي GUI: تشغيله **لا يفتح أي نافذة وحدة تحكم**.
والتشغيل العادي يبدأ الخدمة الخلفية (أيقونة الصينية + مفتاح التشغيل)؛ و`--settings` يفتح
نافذة الإعدادات؛ واختصار قائمة ابدأ يمرّر `--settings`. واختيار الخروج من قائمة الصينية
يوقف الخدمة الخلفية.

لإلغاء التثبيت من `%LOCALAPPDATA%\Programs\Loop4Win` (أو من «التطبيقات المثبّتة» في ويندوز):

```powershell
pwsh -NoProfile -File uninstall.ps1          # يزيل البرنامج والاختصار ومدخل PATH وloop:// والتشغيل التلقائي؛ ويُبقي %APPDATA%\Loop4Win
pwsh -NoProfile -File uninstall.ps1 -Purge   # يزيل أيضًا الإعدادات/الحالة/السجلات/التحديثات (وكذلك %LOCALAPPDATA%\Loop القديم)
```

تجري معالجة الترقية من الإصدارات الأقدم: يوقف المثبّت الخدمة القديمة، ويرحّل مدخلات
`loop://` ومدخلات التشغيل التلقائي عند تسجيل الدخول التي تشير إلى مواضع تثبيت قديمة
(`%APPDATA%\Loop`، `%APPDATA%\Loop\app`، `%LOCALAPPDATA%\Programs\LoopWindows`،
`%LOCALAPPDATA%\Programs\Loop`)، ويحافظ على الإعدادات الموجودة. وعند أول تشغيل، إذا لم يكن
`%APPDATA%\Loop4Win\settings.json` موجودًا بعد، ينسخ التطبيق `settings.json`
و`ui-state.json` و`stash-state.json` من الجذر القديم `%APPDATA%\Loop` دون استبدال
الملفات الموجودة؛ كما يُنسخ `%LOCALAPPDATA%\Loop\ui-state.json` مرة واحدة عند غياب حالة
الواجهة الجديدة. وتبقى المجلدات القديمة نفسها دون مساس (`uninstall.ps1 -Purge` يزيل بيانات
`%LOCALAPPDATA%\Loop` المحلية القديمة). وتشغيل `target\release\Loop4Win.exe` مباشرةً أثناء
التطوير لا يزال يستخدم جذر البيانات نفسه `%APPDATA%\Loop4Win`؛ اضبط مستوى تكامل Medium على
شجرة المشروع/target مرة واحدة (`icacls . /setintegritylevel "(OI)(CI)M"` و`icacls target /setintegritylevel "(OI)(CI)M" /T`)
إذا ورث نسخك المحلي مستوى تكامل Low من بيئة معزولة (sandbox).


## البنية في سطر واحد

`loop-core` (منطق خالص) + `loop-win` (طبقة منصّة Win32) + `loop-app` (`Loop4Win.exe`: الخدمة/الإعدادات/التهيئة/المحدّث) + `loop-cli` (`loop.exe`).

## البناء والتشغيل

المتطلبات: Windows 10/11 (x64)، وRust stable 1.85+ (إصدار 2024؛ يُثبّته `rust-toolchain.toml` تلقائيًا عبر rustup)، وPowerShell 7 (`pwsh`) لسكربتات التثبيت/الحزم. طبقة Win32 خاصة بويندوز فقط؛ ويبقى `loop-core` بـ Rust خالص.

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p loop-app -- --daemon --start-hidden   # الخدمة الخلفية (نظام فرعي GUI، بلا وحدة تحكم)
cargo run -p loop-app -- --settings                # واجهة الإعدادات
cargo run -p loop-cli -- list actions              # واجهة سطر الأوامر (CLI)
pwsh -NoProfile -File scripts/package.ps1          # dist/Loop4Win-<version>.zip + dist/Loop4WinSetup-<version>.exe
```

يبني `scripts/package.ps1` كلا من `loop-app`/`loop-cli`، ويجهّز الحمولة تحت `target/loop-setup-payload` ويعيد بناء `loop-setup` مع `LOOP_PAYLOAD_DIR` بحيث يضمّن المثبّت أحادي الملف الملفات التنفيذية والسكربتات والمستندات نفسها. والنسخة المستنسخة الجديدة التي لا تحتوي `dist/` أو `target/` تُبنى وتُختبر بشكل طبيعي؛ وتتراجع حزمة المثبّت (crate) إلى عنصر نائب يُبلّغ بوضوح عن «payload missing» إلى أن يجهّز `package.ps1` الحمولة.

## التحديثات

ينفّذ `crates/loop-app/src/updater.rs` محدّث ويندوز الموصوف في
`docs/06-automation-cli.md` §12:

- المصدر: GitHub Releases (`/releases/latest` للمستقر، و`/releases` للتطويري؛
  مع `LOOP_UPDATE_FEED_URL`؛ و`LOOP_SKIP_UPDATE_CHECK=1` يعطّل كل عمليات الفحص. وتشير
  المصادر الافتراضية إلى `https://api.github.com/repos/exrun/Loop4Win/releases`؛
  ويمكن للـ forks تجاوز عنوان URL للمصدر أثناء التشغيل؛
- الإعدادات: `updatesEnabled`، `automaticallyUpdate`، `includeDevelopmentVersions`
  (وهي جزء من `settings.json` أصلًا)؛
- التحقّق: يجب أن يحمل ملف `.zip` بصمة `sha256:`؛ وتُتخطّى الإصدارات التي لا تحملها؛
  ويُفحص التنزيل مقابلها قبل استخراج أي شيء؛
- التثبيت: يُستخرج الأرشيف إلى `%APPDATA%\Loop4Win\updates\<version>\`، وتُعاد تسمية
  الملفات التنفيذية العاملة جانبًا (`*.old`) وتُنقل الجديدة إلى مكانها — دون رفع
  الصلاحيات؛ وتُزال المخلفات عند بدء التشغيل التالي. ويُستخدم HTTP عبر WinHTTP من خلال
  غلاف FFI رقيق (`WinHttpClient`)، لذا لا حاجة إلى حزمة TLS/HTTP.

## قيود ويندوز المعروفة (UIPI)

لا يستطيع Loop غير المرفوع الصلاحيات نقل النوافذ التي تعمل بصلاحيات المسؤول أو منحها التركيز.
شغّل Loop بصلاحيات المسؤول إذا كنت بحاجة إلى إدارة النوافذ المرفوعة الصلاحيات.

فروق macOS ← ويندوز (الإيماءات، والصلاحيات، وسلوك الصينية/شريط القوائم، والمحدّث، …) مسجّلة في
الجدول في `docs/02-architecture.md` §9 (W-01…W-31)
و`docs/09-windows-ux-adaptation.md` (U-01…U-21).

## الإعدادات

- الإعدادات / الحالة: `%APPDATA%\Loop4Win\settings.json`، `ui-state.json`، `stash-state.json`
- السجلات: `%APPDATA%\Loop4Win\logs\loop*.log` (يمكن تجاوزها بـ `LOOP_LOG_DIR`)
- تجهيز التحديثات: `%APPDATA%\Loop4Win\updates`
- مجلد البرنامج (الافتراضي للمثبّت): `%LOCALAPPDATA%\Programs\Loop4Win` (جذر الإعدادات: `%APPDATA%\Loop4Win`)

## المستندات

- `docs/00-README.md` — الفهرس، النطاق، ADR
- `docs/02-architecture.md` — البنية، الواجهات، فروق المنصّات (W-01…W-31)
- `docs/06-automation-cli.md` — واجهة سطر الأوامر، بروتوكول الأنبوب، المحدّث (§12)
- `docs/07-implementation-plan.md` — الخطة الرئيسية بصناديق الاختيار والدفعات المتوازية
- `docs/08-ai-runbook.md` — دليل التنفيذ
- `docs/09-windows-ux-adaptation.md` — تكييف تجربة ويندوز (U-01…U-21)
- `docs/release-checklist.md` — قائمة فحص الإصدار (M6-5)
- `docs/PUBLISHING.md` — خطوات النشر على GitHub وفحوص الإصدار والتحقّق من النسخ المستنسخة
- `CHANGELOG.md` — ملاحظات الإصدار

## الترخيص

GPL-3.0-only. انظر `LICENSE`. المشروع الأصلي: `MrKai77/Loop` (GPL-3.0).
