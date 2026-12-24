# RustyNotes release notes

## 0.1.32

- One list of everything in the open document: every note, highlight and question, plus ink, text boxes, covers and placed pictures, in page order. Each row shows its kind, the word it is anchored to, its body, its tag and its page.
- That list filters by kind, by tag, and by exam material.
- Click a row and you land on its page with the thing itself in front of you.
- Save as text writes the whole list to a file.
- A PowerPoint file opens like a PDF: the app converts it on the way in. The converter is an optional pack the app offers to download the first time you open one, so nothing extra is bundled, and with no pack installed PowerPoint files are simply not offered.
- Fixed: a handout deleted outside the app could lose the copies kept for it, so restoring it said the version was gone. The copies are found again once the file comes back.
- The window buttons sit at the far edge of the top bar, where Windows puts them.
- Undo and redo: Ctrl+Z, Ctrl+Shift+Z and Ctrl+Y for notes, ink, text boxes, covers and placed pictures. The shortcut list in Settings has them.
- A handout replaced outside the app: your notes no longer disappear. Accept the warning and they are put back on the new copy, and the warning stops repeating.
- Library: a Drive copy the folder has replaced is marked as needing an update instead of looking offline.
- Library: link a Google Drive folder that is shared by link. Its PDFs show in the library marked as in the cloud, and you download the ones you want, one at a time or with Download all. Nothing is downloaded until you ask.
- Settings: the Drive folder link. The app comes with a key, so the folder works as soon as you install it. The key field sits folded under Advanced and you never need to open it.
- Settings: Download new files automatically for a linked folder, off by default - only turn it on for a folder you trust.
- Themes: five presets - Stirling, Midnight, Ink, Ember and نبيتي. Every colour, font size, spacing, radius, shadow and hairline comes from one set of tokens, so a theme changes the whole app rather than half of it.
- About shows the version of the app you actually installed, read from the installed build, so it cannot drift from the installer.
- Add note opens the editor when you click a word on the page.
- Library: each card shows the first page of its handout, and Quick look shows it too.
- Escape closes every overlay - the sheets, the panels, the palette and the confirms.
- The brand mark takes its colour from the theme. The Windows icon stays as it is, because Windows reads it from a fixed image.
- The footer buttons come from one command list, so they stay in step with the rest of the app.
- Library: folders can be reordered among their siblings - drag one with a drop line, or use Move up and Move down in the folder menu.
- Fixed: dragging a folder in the sidebar no longer raises the window's "Drop to open" veil, and no longer risks opening a document when you let go.
- Library: folders. Make a folder, put a folder inside a folder, and drag a handout into one.
- Library: a folder menu with rename, favourite, colour, shape and delete. Deleting a folder can keep its files in the library or take them out of it, and either way nothing on your disk changes.
- Library: a favourite folder stays at the top of the tree.
- Library: Refresh in the panel head, and it tells you what came in: "3 new handouts came in. 61 were already here."
- Library: removing a handout hides it from the library without touching the file. The removed list in Settings shows what is hidden, which folder each one returns to, and Put back returns it.
- Text boxes: Edit text on the box strip - change the words and press Enter.
- Page operations: a readout of what came with the page - how many marks moved with it, and how many notes landed approximately because their word was not on the page they moved to.
- Settings: Open tabs. Instant switching keeps an open file loaded so a tab comes back at once; Save memory reloads it when you return. Instant switching has a memory budget, and when memory gets tight it drops to Save memory on its own and says so.
- Compress: shows the size before and after, and keeps a copy of the original.
- Export: export a page range, with the notes in their own file.
- Placed items: one list of everything placed in a document - pictures, placed pictures, text boxes, covers - and a row jumps to its page with the item selected.
- Search: search this handout or the whole library, with a count per file and note hits; a result opens the file at the hit.
- Selected element: one strip with move and delete for all four kinds, and a nudge handle that moves 2 points, 10 with Shift.
- Page operations: rotate, delete, reorder, extract, insert and split now carry the notes and the ink into the written file.
- Sheets: every sheet fits the window, with its header and footer pinned.
- OCR: keeps a copy of the file before writing the text layer.
- Versions: each kept version shows its page count and note count.
- Each file reopens on the page and zoom you left it.
- Text editing: an edit no longer loses the notes and marks on a file.
- Pictures: replace a picture in place from the strip beside it.
- Command palette: Ctrl+K.
- Arabic: copy fixes.

## 0.1.32 (العربية)

- قائمة واحدة لكل حاجة في الملف المفتوح: كل نوتة وهايلايت وسؤال، وكمان الحبر ومربعات النص والأغلفة والصور الموضوعة، بترتيب الصفحات. كل صف بيوري نوعه، والكلمة اللي متعلق بيها، ونصه، وتاجه، وصفحته.
- القائمة بتتفلتر بالنوع، وبالتاج، وبمواد الامتحان.
- دوس على صف تنزل على صفحته والحاجة نفسها قدامك.
- "احفظ كنص" بيكتب القائمة كلها في ملف.
- ملف بوربوينت بيفتح زي الـPDF: البرنامج بيحوّله وهو داخل. المحوّل حزمة اختيارية بيعرض تنزيلها أول مرة تفتح ملف، فمفيش حاجة زيادة متضمّنة، ولو الحزمة مش منصّبة ملفات بوربوينت مش بتتعرض أصلاً.
- إصلاح: ملف اتحذف من برّه البرنامج كان ممكن يضيّع النسخ المحفوظة بتاعته، فيبقى الرجوع يقول إن النسخة مش موجودة. النسخ بقت بتتلاقى تاني بعد ما الملف يرجع.
- أزرار النافذة بقت على أقصى طرف الشريط العلوي، زي ما ويندوز بيعمل.
- تراجع وإعادة: Ctrl+Z وCtrl+Shift+Z وCtrl+Y للنوتات والحبر ومربعات النص والأغلفة والصور الموضوعة. وقائمة الاختصارات في الإعدادات فيها الجديد.
- ملف اتغيّر من برّه البرنامج: ملاحظاتك مبقيتش تختفي. اقبل التحذير وترجع على النسخة الجديدة، والتحذير مبقى يتكرر.
- المكتبة: نسخة الدرايف اللي الفولدر بدّلها بتتعلّم إنها محتاجة تحديث بدل ما تبان أوفلاين.
- المكتبة: اربط فولدر جوجل درايف متشارك بلينك. ملفاته بتظهر في المكتبة وعلامة إنها في السحابة، وتنزّل اللي انت عايزه، واحد واحد أو بـ"نزّل الكل". مفيش حاجة بتتنزّل قبل ما تطلب.
- الإعدادات: لينك فولدر الدرايف. البرنامج بييجي بمفتاح، فالفولدر بيشتغل أول ما تنصّب. وخانة المفتاح مطوية تحت "إعدادات متقدمة" ومش محتاج تفتحها.
- الإعدادات: "نزّل الملفات الجديدة تلقائياً" للفولدر المربوط، مقفول افتراضياً - افتحه بس لفولدر بتثق فيه.
- الثيمات: خمسة أشكال - Stirling وMidnight وInk وEmber ونبيتي. كل لون وحجم خط ومسافة واستدارة وظل وخط رفيع جاي من طاقم واحد، فالثيم بيغيّر البرنامج كله مش نصه.
- "حول" بيوري إصدار البرنامج اللي انت منصّبه فعلاً، مأخوذ من النسخة الشغّالة، فمستحيل يختلف عن المثبّت.
- "أضف نوتة" بيفتح المحرر لما تدوس على كلمة في الصفحة.
- المكتبة: كل كارت بيوري الصفحة الأولى من ملفه، و"نظرة سريعة" كذلك.
- Escape بيقفل كل النوافذ - الشيتات واللوحات ولوحة الأوامر والتأكيدات.
- شعار البرنامج بياخد لونه من الثيم. أما أيقونة ويندوز فبتفضل زي ما هي، لأن ويندوز بيقراها من صورة ثابتة.
- أزرار الشريط السفلي بقت من قائمة أوامر واحدة، فبتفضل متسقة مع باقي البرنامج.
- المكتبة: تقدر ترتّب الفولدرات بين إخواتها - اسحب واحد بخط بيّن مكانه، أو من قائمة الفولدر بـ"طلع فوق" و"نزّل تحت".
- إصلاح: سحب فولدر في الشريط الجانبي مبقى بيطلّع غطاء "أفلت لتفتح" بتاع النافذة، ومبقى بيخاطر بفتح ملف لما تسيب.
- المكتبة: فولدرات. اعمل فولدر، وحطّ فولدر جوّه فولدر، واسحب ملف إلى الفولدر.
- المكتبة: قائمة للفولدر فيها إعادة تسمية، ومفضّل، ولون، وشكل، وحذف. وحذف الفولدر يقدر يسيب ملفاته في المكتبة أو يطلّعها منها، وفي الحالتين مفيش حاجة على جهازك بتتغير.
- المكتبة: الفولدر اللي تحطه في المفضّل يفضل في أول الشجرة.
- المكتبة: زر التحديث في رأس اللوحة، وبيقلك اللي دخل: "3 ملفات جديدة دخلت. 61 كانوا موجودين".
- المكتبة: إزالة ملف من المكتبة تخفيه منها من غير ما تلمس الملف نفسه. وقائمة "المزال من المكتبة" في الإعدادات بتوريك المخفي، وكل واحد بيرجع لأنهي فولدر، وزر "رجّعه" بيرجّعه.
- مربعات النص: "تعديل النص" من شريط المربع - غيّر الكلام واضغط Enter.
- عمليات الصفحات: قراءة لما جاء مع الصفحة - كام علامة انتقلت معاها، وكام نوتة نزلت تقريبياً لأن كلمتها مش في الصفحة اللي انتقلت لها.
- الإعدادات: التابات المفتوحة. "تبديل فوري" يخلّي الملف المفتوح محمّل فيرجع التاب على طول؛ و"توفير الذاكرة" يحمّله من جديد لما ترجع. والتبديل الفوري له حد للذاكرة، ولو الرام قربت تخلص بيحوّل لوضع توفير الذاكرة لوحده وبيقلك.
- الضغط: يظهر الحجم قبل وبعد، ويُحفظ أصل الملف.
- التصدير: تصدير نطاق صفحات، والملاحظات في ملف منفصل.
- العناصر الموضوعة: قائمة واحدة لكل ما وُضع في الملف - الصور، والصور الموضوعة، ومربعات النص، والأغلفة - والصف ينقلك إلى صفحته مع تحديد العنصر.
- البحث: ابحث في هذا الملف أو في المكتبة كلها، مع عدد النتائج لكل ملف ونتائج الملاحظات؛ والنتيجة تفتح الملف عند موضعها.
- العنصر المحدد: شريط واحد فيه نقل وحذف للأنواع الأربعة، ومقبض تحريك بمقدار نقطتين، و10 مع Shift.
- عمليات الصفحات: اللف والحذف وإعادة الترتيب والاستخراج والإدراج والتقسيم تنقل الملاحظات والحبر إلى الملف المكتوب.
- النوافذ: كل نافذة داخل حدود الشاشة، ورأسها وتذييلها ثابتان.
- التعرّف على النص: تُحفظ نسخة من الملف قبل كتابة طبقة النص.
- الإصدارات: كل نسخة محفوظة تظهر عدد صفحاتها وعدد ملاحظاتها.
- يفتح كل ملف على الصفحة والتكبير اللذين تركته عليهما.
- تحرير النص: التعديل لم يعد يفقد الملاحظات والعلامات على الملف.
- الصور: استبدال صورة في مكانها من الشريط المجاور لها.
- لوحة الأوامر: Ctrl+K.
- العربية: تصحيحات في النصوص.

## 0.1.20

- Library: folders. Make a folder, put a folder inside a folder, and drag a handout into one.
- Library: a folder menu with rename, favourite, colour, shape and delete. Deleting a folder can keep its files in the library or take them out of it, and either way nothing on your disk changes.
- Library: a favourite folder stays at the top of the tree.
- Library: Refresh in the panel head, and it tells you what came in: "3 new handouts came in. 61 were already here."
- Library: removing a handout hides it from the library without touching the file. The removed list in Settings shows what is hidden, which folder each one returns to, and Put back returns it.
- Text boxes: Edit text on the box strip - change the words and press Enter.
- Page operations: a readout of what came with the page - how many marks moved with it, and how many notes landed approximately because their word was not on the page they moved to.
- Settings: Open tabs. Instant switching keeps an open file loaded so a tab comes back at once; Save memory reloads it when you return. Instant switching has a memory budget, and when memory gets tight it drops to Save memory on its own and says so.
- Compress: shows the size before and after, and keeps a copy of the original.
- Export: export a page range, with the notes in their own file.
- Library: choose the handouts folder once, then refresh it and read "3 new, 61 already there, 2 skipped".
- Placed items: one list of everything placed in a document - pictures, placed pictures, text boxes, covers - and a row jumps to its page with the item selected.
- Search: search this handout or the whole library, with a count per file and note hits; a result opens the file at the hit.
- Selected element: one strip with move and delete for all four kinds, and a nudge handle that moves 2 points, 10 with Shift.
- Page operations: rotate, delete, reorder, extract, insert and split now carry the notes and the ink into the written file.
- Sheets: every sheet fits the window, with its header and footer pinned.
- OCR: keeps a copy of the file before writing the text layer.
- Versions: each kept version shows its page count and note count.
- Each file reopens on the page and zoom you left it.
- Text editing: an edit no longer loses the notes and marks on a file.
- Pictures: replace a picture in place from the strip beside it.
- Command palette: Ctrl+K.
- Arabic: copy fixes.

## 0.1.20 (العربية)

- المكتبة: فولدرات. اعمل فولدر، وحطّ فولدر جوّه فولدر، واسحب ملف إلى الفولدر.
- المكتبة: قائمة للفولدر فيها إعادة تسمية، ومفضّل، ولون، وشكل، وحذف. وحذف الفولدر يقدر يسيب ملفاته في المكتبة أو يطلّعها منها، وفي الحالتين مفيش حاجة على جهازك بتتغير.
- المكتبة: الفولدر اللي تحطه في المفضّل يفضل في أول الشجرة.
- المكتبة: زر التحديث في رأس اللوحة، وبيقلك اللي دخل: "3 ملفات جديدة دخلت. 61 كانوا موجودين".
- المكتبة: إزالة ملف من المكتبة تخفيه منها من غير ما تلمس الملف نفسه. وقائمة "المزال من المكتبة" في الإعدادات بتوريك المخفي، وكل واحد بيرجع لأنهي فولدر، وزر "رجّعه" بيرجّعه.
- مربعات النص: "تعديل النص" من شريط المربع - غيّر الكلام واضغط Enter.
- عمليات الصفحات: قراءة لما جاء مع الصفحة - كام علامة انتقلت معاها، وكام نوتة نزلت تقريبياً لأن كلمتها مش في الصفحة اللي انتقلت لها.
- الإعدادات: التابات المفتوحة. "تبديل فوري" يخلّي الملف المفتوح محمّل فيرجع التاب على طول؛ و"توفير الذاكرة" يحمّله من جديد لما ترجع. والتبديل الفوري له حد للذاكرة، ولو الرام قربت تخلص بيحوّل لوضع توفير الذاكرة لوحده وبيقلك.
- الضغط: يظهر الحجم قبل وبعد، ويُحفظ أصل الملف.
- التصدير: تصدير نطاق صفحات، والملاحظات في ملف منفصل.
- المكتبة: اختر مجلد الملفات مرة واحدة، ثم حدّثه واقرأ "3 جديد، 61 موجود، 2 تم تخطيه".
- العناصر الموضوعة: قائمة واحدة لكل ما وُضع في الملف - الصور، والصور الموضوعة، ومربعات النص، والأغلفة - والصف ينقلك إلى صفحته مع تحديد العنصر.
- البحث: ابحث في هذا الملف أو في المكتبة كلها، مع عدد النتائج لكل ملف ونتائج الملاحظات؛ والنتيجة تفتح الملف عند موضعها.
- العنصر المحدد: شريط واحد فيه نقل وحذف للأنواع الأربعة، ومقبض تحريك بمقدار نقطتين، و10 مع Shift.
- عمليات الصفحات: اللف والحذف وإعادة الترتيب والاستخراج والإدراج والتقسيم تنقل الملاحظات والحبر إلى الملف المكتوب.
- النوافذ: كل نافذة داخل حدود الشاشة، ورأسها وتذييلها ثابتان.
- التعرّف على النص: تُحفظ نسخة من الملف قبل كتابة طبقة النص.
- الإصدارات: كل نسخة محفوظة تظهر عدد صفحاتها وعدد ملاحظاتها.
- يفتح كل ملف على الصفحة والتكبير اللذين تركته عليهما.
- تحرير النص: التعديل لم يعد يفقد الملاحظات والعلامات على الملف.
- الصور: استبدال صورة في مكانها من الشريط المجاور لها.
- لوحة الأوامر: Ctrl+K.
- العربية: تصحيحات في النصوص.

## 0.1.18

- Library: a folder tree. Make folders, put folders inside folders, and drag a handout into one.
- Library: a folder menu with rename, favourite, colour, shape and delete. Deleting a folder leaves the handouts in the library, unfiled.
- Library: a folder you mark as favourite stays at the top of the tree.
- Text boxes: Edit text on the box strip - change the words and press Enter.
- Compress: shows the size before and after, and keeps a copy of the original.
- Export: export a page range, with the notes in their own file.
- Library: choose the handouts folder once, then refresh it and read "3 new, 61 already there, 2 skipped".
- Placed items: one list of everything placed in a document - pictures, placed pictures, text boxes, covers - and a row jumps to its page with the item selected.
- Search: search this handout or the whole library, with a count per file and note hits; a result opens the file at the hit.
- Selected element: one strip with move and delete for all four kinds, and a nudge handle that moves 2 points, 10 with Shift.
- Page operations: rotate, delete, reorder, extract, insert and split now carry the notes and the ink into the written file.
- Sheets: every sheet fits the window, with its header and footer pinned.
- OCR: keeps a copy of the file before writing the text layer.
- Versions: each kept version shows its page count and note count.
- Each file reopens on the page and zoom you left it.
- Text editing: an edit no longer loses the notes and marks on a file.
- Pictures: replace a picture in place from the strip beside it.
- Command palette: Ctrl+K.
- Arabic: copy fixes.

## 0.1.18 (العربية)

- المكتبة: شجرة فولدرات. اعمل فولدرات، وحطّ فولدر جوّه فولدر، واسحب ملف إلى الفولدر.
- المكتبة: قائمة للفولدر فيها إعادة تسمية، ومفضّل، ولون، وشكل، وحذف. وحذف الفولدر يسيب الملفات في المكتبة من غير فولدر.
- المكتبة: الفولدر اللي تحطه في المفضّل يفضل في أول الشجرة.
- مربعات النص: "تعديل النص" من شريط المربع - غيّر الكلام واضغط Enter.
- الضغط: يظهر الحجم قبل وبعد، ويُحفظ أصل الملف.
- التصدير: تصدير نطاق صفحات، والملاحظات في ملف منفصل.
- المكتبة: اختر مجلد الملفات مرة واحدة، ثم حدّثه واقرأ "3 جديد، 61 موجود، 2 تم تخطيه".
- العناصر الموضوعة: قائمة واحدة لكل ما وُضع في الملف - الصور، والصور الموضوعة، ومربعات النص، والأغلفة - والصف ينقلك إلى صفحته مع تحديد العنصر.
- البحث: ابحث في هذا الملف أو في المكتبة كلها، مع عدد النتائج لكل ملف ونتائج الملاحظات؛ والنتيجة تفتح الملف عند موضعها.
- العنصر المحدد: شريط واحد فيه نقل وحذف للأنواع الأربعة، ومقبض تحريك بمقدار نقطتين، و10 مع Shift.
- عمليات الصفحات: اللف والحذف وإعادة الترتيب والاستخراج والإدراج والتقسيم تنقل الملاحظات والحبر إلى الملف المكتوب.
- النوافذ: كل نافذة داخل حدود الشاشة، ورأسها وتذييلها ثابتان.
- التعرّف على النص: تُحفظ نسخة من الملف قبل كتابة طبقة النص.
- الإصدارات: كل نسخة محفوظة تظهر عدد صفحاتها وعدد ملاحظاتها.
- يفتح كل ملف على الصفحة والتكبير اللذين تركته عليهما.
- تحرير النص: التعديل لم يعد يفقد الملاحظات والعلامات على الملف.
- الصور: استبدال صورة في مكانها من الشريط المجاور لها.
- لوحة الأوامر: Ctrl+K.
- العربية: تصحيحات في النصوص.

## 0.1.17

- Compress: shows the size before and after, and keeps a copy of the original.
- Export: export a page range, with the notes in their own file.
- Library: choose the handouts folder once, then refresh it and read "3 new, 61 already there, 2 skipped".
- Placed items: one list of everything placed in a document - pictures, placed pictures, text boxes, covers - and a row jumps to its page with the item selected.
- Search: search this handout or the whole library, with a count per file and note hits; a result opens the file at the hit.
- Selected element: one strip with move and delete for all four kinds, and a nudge handle that moves 2 points, 10 with Shift.
- Page operations: rotate, delete, reorder, extract, insert and split now carry the notes and the ink into the written file.
- Sheets: every sheet fits the window, with its header and footer pinned.
- OCR: keeps a copy of the file before writing the text layer.
- Versions: each kept version shows its page count and note count.
- Each file reopens on the page and zoom you left it.
- Text editing: an edit no longer loses the notes and marks on a file.
- Pictures: replace a picture in place from the strip beside it.
- Command palette: Ctrl+K.
- Arabic: copy fixes.

## 0.1.17 (العربية)

- الضغط: يظهر الحجم قبل وبعد، ويُحفظ أصل الملف.
- التصدير: تصدير نطاق صفحات، والملاحظات في ملف منفصل.
- المكتبة: اختر مجلد الملفات مرة واحدة، ثم حدّثه واقرأ "3 جديد، 61 موجود، 2 تم تخطيه".
- العناصر الموضوعة: قائمة واحدة لكل ما وُضع في الملف - الصور، والصور الموضوعة، ومربعات النص، والأغلفة - والصف ينقلك إلى صفحته مع تحديد العنصر.
- البحث: ابحث في هذا الملف أو في المكتبة كلها، مع عدد النتائج لكل ملف ونتائج الملاحظات؛ والنتيجة تفتح الملف عند موضعها.
- العنصر المحدد: شريط واحد فيه نقل وحذف للأنواع الأربعة، ومقبض تحريك بمقدار نقطتين، و10 مع Shift.
- عمليات الصفحات: اللف والحذف وإعادة الترتيب والاستخراج والإدراج والتقسيم تنقل الملاحظات والحبر إلى الملف المكتوب.
- النوافذ: كل نافذة داخل حدود الشاشة، ورأسها وتذييلها ثابتان.
- التعرّف على النص: تُحفظ نسخة من الملف قبل كتابة طبقة النص.
- الإصدارات: كل نسخة محفوظة تظهر عدد صفحاتها وعدد ملاحظاتها.
- يفتح كل ملف على الصفحة والتكبير اللذين تركته عليهما.
- تحرير النص: التعديل لم يعد يفقد الملاحظات والعلامات على الملف.
- الصور: استبدال صورة في مكانها من الشريط المجاور لها.
- لوحة الأوامر: Ctrl+K.
- العربية: تصحيحات في النصوص.

## 0.1.16

- Compress: shows the size before and after, and keeps a copy of the original.
- Export: export a page range, with the notes in their own file.
- Library: refresh the folder and import new handouts without changing the folder.
- OCR: keeps a copy of the file before writing the text layer.
- Versions: each kept version shows its page count and note count.
- Each file reopens on the page and zoom you left it.
- Text editing: an edit no longer loses the notes and marks on a file.
- Pictures: replace a picture in place, or delete it, from the strip beside it.
- Search: search the open file, and search the library.
- Command palette: Ctrl+K.
- Arabic: copy fixes.

## 0.1.16 (العربية)

- الضغط: يظهر الحجم قبل وبعد، ويُحفظ أصل الملف.
- التصدير: تصدير نطاق صفحات، والملاحظات في ملف منفصل.
- المكتبة: تحديث المجلد واستيراد الملفات الجديدة دون تغيير المجلد.
- التعرّف على النص: تُحفظ نسخة من الملف قبل كتابة طبقة النص.
- الإصدارات: كل نسخة محفوظة تظهر عدد صفحاتها وعدد ملاحظاتها.
- يفتح كل ملف على الصفحة والتكبير اللذين تركته عليهما.
- تحرير النص: التعديل لم يعد يفقد الملاحظات والعلامات على الملف.
- الصور: استبدال صورة في مكانها أو حذفها من الشريط المجاور لها.
- البحث: بحث في الملف المفتوح، وبحث في المكتبة.
- لوحة الأوامر: Ctrl+K.
- العربية: تصحيحات في النصوص.

## 0.1.15

- Compress: shows the size before and after, and keeps a copy of the original.
- Export: export a page range, with the notes in their own file.
- Library: refresh the folder and import new handouts without changing the folder.
- OCR: keeps a copy of the file before writing the text layer.
- Versions: each kept version shows its page count and note count.
- Each file reopens on the page and zoom you left it.
- Text editing: an edit no longer loses the notes and marks on a file.
- Search: search the open file, and search the library.
- Command palette: Ctrl+K.
- Arabic: copy fixes.

## 0.1.15 (العربية)

- الضغط: يظهر الحجم قبل وبعد، ويُحفظ أصل الملف.
- التصدير: تصدير نطاق صفحات، والملاحظات في ملف منفصل.
- المكتبة: تحديث المجلد واستيراد الملفات الجديدة دون تغيير المجلد.
- التعرّف على النص: تُحفظ نسخة من الملف قبل كتابة طبقة النص.
- الإصدارات: كل نسخة محفوظة تظهر عدد صفحاتها وعدد ملاحظاتها.
- يفتح كل ملف على الصفحة والتكبير اللذين تركته عليهما.
- تحرير النص: التعديل لم يعد يفقد الملاحظات والعلامات على الملف.
- البحث: بحث في الملف المفتوح، وبحث في المكتبة.
- لوحة الأوامر: Ctrl+K.
- العربية: تصحيحات في النصوص.
