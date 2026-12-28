# Decisions and known gaps

The [design](superpowers/specs/2026-12-27-pdf-editor-design.md) says what the app should do and leaves the rest to the builder. These are the choices made on the way, sorted by where you'd notice them. Where a wrong choice would cost something, that's said too. Every one of them can be changed.

## Merging and pages

- The page list shows two pages per row, so six ticket pages fit without scrolling.
- Files dropped together are one step to undo. Undo never takes the first file away, because an empty window would look like a loss.
- Scrolling selects the page in the middle of the view, unless several are selected. Rotate and Delete then mean the page you're looking at.
- What's in the middle of the view stays there when the window or a page gets another size. Only the start of the document stays at the top.
- The app stays open without a window, like other Mac apps. It doesn't make itself the default app for PDFs.
- A file that's already open comes to the front in its window, with your changes. It's opened anew only if something else has changed it since.
- "This file is locked" and "this file is signed" are said once per file while the app runs. Several such files in one drop are one question.
- A merged file takes its title from the first one.
- Pages measured in larger units look like in Preview, which ignores those units. *If wrong: such rare pages, mostly large plans, print smaller than from Acrobat.*
- Attached files and document scripts are carried over. An e-invoice without its data file would be worthless. Only "Save Selected Pages As…" leaves attached files out: nothing in the window shows them, so you'd give them away without knowing.
- A digital signature's picture stays as a plain stamp, and the signature itself goes. Saving breaks it in any case, and a broken one shows up as an error in Acrobat. *If wrong: the field can't be signed again.*
- A page taken out of a file brings only the pictures and fonts it uses. One real file saved every single page with 1.9 MB before. *If wrong: a page could lose something that other programs find in an unusual way. 426 single pages of 90 real files look the same as before.*

## Saving and closing

- The Save button is at the top right, where Mac windows have it, not at the bottom right as in the sketch.
- Suggested names skip files that exist ("(edited 2)", "(page 3)", "(2 pages)").
- If a file can't be read or written, the app says why and what helps, such as unlocking it in the Finder or allowing access in System Settings.
- Saving over a file keeps its tags, comments and creation date, which the Finder stores outside of it.
- Save asks before it writes over a file that something else has changed since. If nothing changed in the window, it leaves the file alone.
- If you remove all pages and then add others, that's a new document. Save asks for a new place and doesn't write over the old one.
- A window writes one file after another, so the newest version ends up on the disk. If that takes longer than 0.3 seconds, "Saving…" shows below the name.
- A merge that isn't saved counts as unsaved, so closing asks.
- Quitting from the Dock and logging out ask about unsaved changes too.
- When you quit, windows with unsaved changes close one by one as you answer. *If wrong: after "Cancel" at a later one, you have to open the earlier ones again.*
- Closing a window whose pages were all removed doesn't ask, because nothing is left to save. The file on the disk stays as it was last saved. *If wrong: changes from before you removed the pages are gone.*
- What you type in one go is one step to undo, like in TextEdit.
- Files dropped while a dialog is open are ignored.
- Files are saved as PDF 1.7, or 2.0 if one of them was.

## Text that's already there

- A gap splits a line into two boxes when it's clearly wider than the line's own spaces, about two of them. Ticket columns are often that close. *If wrong: "Join boxes" puts it right.*
- When it isn't clear whether lines are one text, they stay apart, so editing one never moves another. *If wrong: "Join boxes" again.*
- Rows of dots and list numbers are boxes of their own. A longer title then doesn't push the page number away.
- A joined box flows like a paragraph if its lines look like one. Otherwise, as in an address, it keeps its lines and each can grow. Splitting or joining alone never changes the page.
- Double-clicking a paragraph's handle goes back to its width in the file. "As wide as the text needs" is only for single lines.
- A hyphen that split a word at the end of a line goes when the word fits on one line again, unless the page has that word with a hyphen elsewhere. *If wrong: a real hyphen has to be typed again.*
- In stretched paragraphs, spaces may shrink by up to a fifth to keep a word on its line, as typesetting programs do. A changed digit then rarely wraps the paragraph anew.
- Text below a later solid box or picture can't be clicked, because many online editors cover old text with a white box. *If wrong: a letter below a picture that's only partly see-through can't be edited.*
- Text that would be cut off or hidden in its old place goes to the top of the page, with its colour and layer. *If wrong: it's above something that used to be above it.*
- The amber outline only counts letters you added or moved. Many files have boxes that touch already.
- Text that has grown over the next table cell is two boxes when you open the file again. The amber outline warns about it. *If wrong: "Join boxes" puts it right.*
- Dragged text stays on its page, because letters beyond the edge would be lost. It can't go to another page either, since its fonts belong to this one. *If wrong: it has to be copied into a new box there.*
- A triple click selects the line you see. Tab does nothing, because PDFs have no tabs.
- A click on the title leaves the keyboard in the text, so you can move the window while you type.
- Shift-click chooses several boxes, Backspace deletes them, Escape lets go.

## Fonts

- Before a word switches fonts, other copies of the same font in the file are tried, without a notice. Chrome puts one font into a file several times, each with a few letters.
- The closest font is found by comparing the real letters: width, height and amount of ink. Names in PDFs are too often missing or wrong.
- Letters keep the PDF's font in memory even while a replacement shows. Deleting the missing letter brings the word back exactly as it was.
- Characters that only look alike, such as the two kinds of "µ", count as different. *If wrong: a word switches its font without need, and the app says so.*
- In fonts made of drawings, a space that has no drawing shows as "�" while you type. It's saved as it was.
- Chinese and Japanese characters switch one by one, as there are no spaces between words.
- Typed letters aren't joined into ligatures, so the caret has a place between any two. Pairs such as AV do move closer.
- A font switch is said once per pair of fonts, "this text can't be changed" once per page, and a letter that no font has every time.
- The font bar has 24 colours and those of the page. There's no colour picker.
- A click on the size selects it, so you can type another one right away. It counts however you go on, with Enter, Tab or a click somewhere else. Escape brings the old one back.

## Underlines, markers and links

- They belong to their letters, so typed text takes them over from the letter in front of it. *If wrong: text typed right after a link belongs to the link.*
- An underline with gaps for letters like "g" becomes a plain line below changed words.
- A line in the colour of its words takes their new colour, and gets thicker with larger letters.
- Lines that meet other lines, areas with round corners, and links wider than their text stay where they are. They look like tables, cells and buttons. *If wrong: such a line keeps its old length.*

## Comments and form fields

- What you add is always visible. A field or comment that would hide it becomes part of the page, with those below it. Empty fields, markers, links and comment icons stay what they are. *If wrong: such a field can't be filled in any more in another program.*
- Some programs only store what was filled in, and leave drawing it to others. The app draws such text and choice fields when it opens the file, and saves them like that, so they look the same everywhere. *If wrong: letters could be a little larger or smaller than in the program that filled them in.*
- Text that's too long for its field gets smaller, because fields can't be scrolled here.
- If a form field is shown in two places and you edit one of them, the other keeps its text. *If wrong: the two places say different things.*
- A form's own list of values keeps the words you replaced on the page, as the design says. *If wrong: someone who reads the raw file can find the old words.*
- The second description that some forms carry (XFA) goes when you save. With it, Acrobat would show the old form without your changes. *If wrong: such a form can't be filled in in Acrobat any more.*
- When you change text that a comment is about, and the comment has one of the words that went, its text goes too. *If wrong: the comment has to be written again.*

## New text

- After one new box, the tool goes back to "Edit text". The next click is usually meant for text that's there. *If wrong: ten boxes take ten more presses of T.*
- "The style you used last" is that of the last new box whose whole look you changed. It's kept after a restart.
- A right click beside text offers "Add text".

## Pictures and signatures

- A picture starts at two pixels per point and at most half the page, and it's picked up right away.
- JPEGs go in as they are, without the camera's notes such as where a photo was taken.
- Pictures can be dragged to another page, but their middle always stays on one.
- A picture dropped on the page list or an empty window is refused with a hint. The app doesn't make pages from pictures.
- Signatures are kept in `~/Library/Application Support/PDF Rust/signatures`, unencrypted. *Whoever can use this Mac account can open them.*
- An imported photo of a signature loses its paper. *If wrong: a very faint pencil signature could keep it.*
- A click beside a dialog doesn't close it. Cancel, Escape and the cross do.

## Highlighting and drawing

- Both tools stay picked until you put them away, because people mark several places in a row.
- A letter is marked as soon as the pointer is on it.
- Away from text, and on scans, the highlighter marks a band as tall as a line of text. *If wrong: a crooked scan gets a straight band.*
- The first click on a highlight or drawing picks it up, a second one edits the text below.
- There's no eraser. A right click offers "Delete".
- The click that brings a window to the front doesn't draw, mark or add anything. It only puts the caret into text.

## Smaller files

- The levels are in a dialog of their own and start at Medium. Save keeps the level a file was saved with, a plain "Save as…" goes back to original quality.
- Only pictures change. Those below 4 KB stay, and a new version is used only if it saves at least a fifth.
- A picture on a page longer than A3 is treated as if the page were A3 when it has fewer than 100 pixels per inch. Preview and many scanning programs make pages as large as the pixel count. *If wrong: a real poster of that kind loses detail, at a level you chose.*
- Print colours become screen colours in pictures that shrink. *If wrong: colours differ a little in some programs, by about 5 of 255 on average in macOS's engine.*
- Black and white pictures, stencils and other special kinds stay as they are.

## Passwords

- Files are locked with AES-256, and one password opens the file and allows everything. *If wrong: you can't hand out a file that opens but asks others not to change it.*
- Passwords longer than 127 bytes, or with characters the format forbids, are refused. No program could open such a file again.
- A new password is typed twice, because a typo would lock you out.
- If a file had a password, the app asks about it for every new file, and again when pages from another locked file came in.
- The password of an open file stays in memory while the app runs, and is never written to disk.
- Locked files are about 1 % larger. The sizes in the dialog include that.

## Damaged files

- If something can't be read where it should be, the app shows and saves what can be found by searching. Of randomly damaged copies, 0.1 % look different when saved. Without this it was up to 40 %.
- A page that takes over 10 seconds to draw isn't tried again until the file is reopened. Nothing on it can be changed, but it can be moved, turned and deleted, and it's saved as it is.
- A click waits at most a tenth of a second for a page's text. Real pages take a few milliseconds, but for a damaged one it could be forever. *If wrong: on a very full page, the first click only says that it's still being read.*
- A pattern that a damaged number made nearly endless is cut down.
- A page turned by an impossible angle isn't turned, and one without an area becomes a blank A4 page.
- Things that a later change deleted aren't shown, even if a page still mentions them.

## Inside

- A changed page is drawn from a one-page PDF made by the code that saves, so the screen can't differ from the file.
- Changed drawings are added as new ones and the original isn't touched, so a change can't reach other pages by accident.
- Letters are drawn without hinting, which came closer to macOS on 155 real pages. *If wrong: text looks a little softer on low-resolution screens.*
- The app uses mimalloc instead of macOS's own memory allocator, which kept 3.7 GB after a large picture was moved 20 times. It's 209 MB now.
- LaTeX and Ghostscript files are tested on this Mac only. Other people wrote them, so they aren't in the repository.

## Known gaps

- Filling in forms, printing and searching are left to Preview, as the design says.
- There's no autosave. If the app crashes, changes since the last save are gone.
- Only text can be copied and pasted, not pictures or pages. Shift and the arrow keys don't select several pages.
- Attachments can't be dragged straight out of Mail, because the window only takes files that exist already. Save them first.
- The keyboard doesn't scroll the pages, and VoiceOver has no names for the zoom buttons and the pens' thickness and colours.
- There's no About window and no "Open Recent" menu. The Dock has the recent files.
- Page labels (i, ii, 1, 2), the opening view and XMP metadata aren't kept when saving.
- Fonts with adjustable weight only offer their normal one.
- Only PNG and JPEG pictures can be added. For others, such as HEIC photos from a phone, the app says how to convert them.
- Text in scripts whose letters join up, change places or run from right to left, such as Arabic, Hebrew, Thai and those of India, can't be changed or typed. Emoji can't be typed either, because PDF fonts have no coloured pictures. The app says so.
- A highlight doesn't follow when the text below it changes, until the file is saved and opened again. Highlights from other programs that cover several lines never follow.
- Check boxes and buttons that a file has no drawing for aren't shown. The same goes for fields filled in with those scripts. Other programs still draw them.
- Nothing says that a file was damaged. Parts that nothing could recover are missing.
- The coloured frames LaTeX puts around links aren't drawn. A link goes, together with its frame, when its target page isn't in the document any more.
- On two of 72 real pages, a typed letter takes longer than 1/30 s to show. The slowest is a dictionary page with 102,034 letters, at about 0.4 s.
- Long documents get slower. In a development build, a letter took 20 ms with 10 pages, 31 ms with 200 and 89 ms with 1,000.

Small things that were found and left as they are:

- A typed character can take over a raised shape, such as that of the "2" in "m²".
- A "´" that stands alone before a space splits its line into two boxes.
- Recoloured text takes its transparency from the last letters of the box.
- If boxes can't be joined, they aren't chosen any more afterwards.
- The notice about a switched font says "that word" even if it was several.
- Files dropped into the page list go to the place you meant when you dropped them, even if the pages changed while they were read.
- A page can flash white for a moment when it's turned.
- A damaged page size can look different in the window than in the saved file.
- When a file is made smaller, a picture that only shows through a stencil isn't counted.
- Absurd coordinates in a damaged file cause an overflow error in development builds. The finished app carries on.

## Not tried yet

These should work, but nobody has checked them with the finished app:

- Logging out of the Mac with unsaved changes
- Network drives of Windows computers (SMB). A WebDAV drive works, and so do sticks formatted as exFAT, FAT and HFS+.
- How saved files look in Chrome and Acrobat. They were compared in macOS's own engine and in Poppler.
- "Smaller file…" with a photo
- The Mac's question whether the app may use Downloads, Documents or the desktop
- VoiceOver
