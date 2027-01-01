# Translating Rustify My Windows

The apps and plugins are in English, Spanish, Portuguese (Brazil), French, German, Italian and Simplified Chinese. They follow the
language of Windows, or the one chosen in Control Panel > Rustify My Windows > Language. The first translations were made by a
machine: corrections are welcome, and so are new languages.

## The files

Each app and plugin has its texts in `lang/<code>.txt` of its folder (`apps/Rusty Paint/lang/es.txt`), and the ones they share are
in `shared/lang`. `lang/en.txt` has every English text, under the source file it comes from. A file is plain text in UTF-8: the
English text on a line, and on the next one a tab and the translation.

```text
# a line with # is a note
Copy {0} to {1}
	Copiar {0} a {1}
{0} item|{0} items
	{0} elemento|{0} elementos
```

- Keep `{0}`, `{1}`... all of them; their order can change. A translation that loses one isn't used.
- `\n` is a new line and `\t` a tab. After the tab of a menu comes its shortcut: leave it as it is.
- `|` separates the text for one from the text for many.
- `&` in a menu goes before the letter that chooses it.
- Use the words that Windows itself has in your language, and keep button texts short.
- What is missing is shown in English, so a file doesn't have to be complete.

## Trying a change without building

Put a file at `%APPDATA%\RustifyMyWindows\lang\<app>\<code>.txt`, with only the texts you want to change. It comes before ours. `<app>`
is `rusty-explorer`, `rusty-taskmanager`, `rusty-paint`, `rusty-photos`, `rusty-notepad`, `rusty-shell`, `rusty-camera`, `rusty-calculator`,
`rustify-my-windows` (the installer) or the id of a plugin. Then start the app again. The button of the Language page opens that
folder.

## Sending it

Change the files of the repository and open a pull request. `.\lang.ps1` says how many texts each language lacks, and `.\lang.ps1 es`
lists them. A new language needs a file in every `lang` folder (copy `lang/en.txt` as a start), and its code and name in
`shared/i18n.rs`: `LANGUAGES`, `SHARED`, `lang_files!` and `language()`.

## For who writes code

Texts for the user go in `tr!`, `tf!` or `tn!`; see the top of `shared/i18n.rs`. What is compared, saved, sent or logged stays in
English. Texts of a `const` table stay in English there and are translated where they are drawn. Add new texts to `lang/en.txt`.
