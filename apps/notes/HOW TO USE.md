# Cosmos Notes

Write and draw on the same page: a document editor like Word and a notebook like Samsung Notes in one app.
It is part of Cosmos Suite.

## Start

1. Put the `GalaxyNotes` folder next to the other Cosmos Suite apps and double-click `GalaxyNotes.exe`.
2. **New note** gives you a lined page for the pen. **New document** gives you an empty page for text.
   Both can do everything; only the start differs.
3. Notes save by themselves, in `Documents\Cosmos Notes`. The library shows them with a picture of their first page.
   The search there looks through the text of all notes. The button beside it sorts by name or by date.
4. A right-click on a note renames, copies, moves or deletes it; one on a folder renames or deletes the folder. You can also
   drag a note onto a folder.

To open Word files with it by default: Settings → About → Default app. This changes only your own Windows account.

## Text

- Styles, font, size, bold, italic, underline, colours, lists, checklists, line spacing and links are in the second row.
- At the start of a line, `#` and a space makes a heading, `-` a list, `1.` a numbered list, `[]` a checklist, `>` a quote.
- **Table** in the first row: choose the size. Tab goes to the next cell; in the last one it adds a row.
- Headings make the outline (the button with the lines on the right). A click jumps there.
- Page size, margins, paper, lines, header, footer and page numbers: the page button on the right.

## Spelling and grammar

- The tile on the right lists the mistakes in the document, in German and English, also mixed. In the text, spelling has a
  red wave and grammar a blue one.
- Click a correction to use it, or click the sentence to see it in the document. The crossed-out eye ignores a mistake,
  **+** puts a word in your dictionary. **F7** goes to the next mistake. A right-click on a marked word offers the same.
- **Correct all** changes everything that has one clear correction. Names and words with several possible corrections stay
  for you to decide. One Ctrl+Z undoes it.
- The button with the A and the tick opens and closes the tile. The marks can be turned off in Settings → Writing.
- The checker is the one of Cosmos Write, which has to be in the folder `GalaxyWrite` next to this app; its background
  part doesn't have to run. It shares Write's dictionary and languages. Without Cosmos Write, only spelling is checked,
  with the dictionaries Windows has. No text leaves this PC.

## Pen

- Five pens: fountain pen, ballpoint, pencil, brush and highlighter. Each remembers its colour and width.
- A real pen always draws, with pressure. Its eraser end erases, its side button selects.
- One finger draws and two fingers move and zoom the page. In Settings you can let one finger move the page instead.
- **Clean shapes:** hold still at the end of a line, circle, rectangle or triangle. Shift draws a straight line with the mouse.
- **Select:** circle something, then move it, pull a corner, change its colour, copy or delete it.
- Drawings stay with their paragraph when the text above them grows.

## Files

| | Open | Save |
|---|---|---|
| Cosmos note (`.cosmosnote`) | yes | by itself |
| Word (`.docx`) | yes | yes, Ctrl+S |
| Markdown, text | yes | yes, Ctrl+S; drawings need a note, and the app asks |
| PDF | as paper to write on; the PDF itself isn't changed | as a new PDF |
| Pictures | in a note | each page as PNG |

In Word files, drawings are saved as pictures, so they can't be changed with the pen after opening the file again.
Comments, tracked changes, joined table cells, footnotes and columns aren't supported. If a Word file has something
Cosmos Notes would lose, it asks before saving over it. Keep the note itself if you want to go on drawing.

**Changed somewhere else:** when a file changes on another PC or in another program while it is open here, Cosmos Notes shows
the new version. If you had changes of your own, both are kept: yours is saved beside it as "(my version)".

**Signing out:** your notes are saved first. Unsaved changes to Word, Markdown and text files are kept too and are back, still
unsaved, the next time you open Cosmos Notes.

## What's new in 0.4.0

- Folders can be renamed, notes duplicated, and the library sorted by name.
- The star on a note reacts to every click. Before, it could disappear under the pointer.
- Changing only capital letters in a name works. Before, the note got a "(2)".
- Deleting a folder closes the notes from it that are open. Before, writing in one of them brought the folder back.
- **Recently opened** no longer stops the window when a file in it lies on a drive that doesn't answer.

## Not included yet

Audio recordings, turning handwriting into text, searching handwriting or the text inside PDFs, and sync between PCs
(you can put the notes folder in OneDrive).

All shortcuts: Settings → Shortcuts. Everything stays on this PC; only the update check uses the internet.
