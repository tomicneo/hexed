<p align="center">
  <img src="assets/readme/banner.png" alt="hexed: a black hole with its glowing disc, and the name below it">
</p>

> Probably slightly overfitted to my needs in exploring Win32 structures within binaries and modules. Yes, this was made entirely by Claude Opus 5.6 during the double usage period, merry christmas 🎄💚
>
> Sincerely yours, 僕ちゃん。

<p align="center">
  <b>A hex editor, disassembler, decompiler and debugger for reverse engineering on Windows.</b><br>
  With classes over live memory, as in ReClass. One file, no installation, and every view knows what the others have found out.
</p>

## Features

### It sees structures, not only bytes

- **Windows structures are recognised by themselves**, in files and in the memory of a running program. PE, ELF and Mach-O are taken apart when you open them.
- **Markers inside the bytes** (`Ctrl+Shift+K`) show where each structure begins and ends while you scroll.
- **Offsets lead somewhere.** A number that points to something is underlined, and `Enter` follows it, whether it is an address, an RVA or a file offset. Arrays of RVAs are recognised as arrays, with the names they lead to.
- **The way back is written down.** The trail at the bottom shows how you got here, as an expression or as C.
- `Y` reads any bytes as a type: one that is built in, one from a PDB, or one you write yourself. **Types** says what the bytes at the cursor may be before you ask.
- **Structure** is the map of the file, with what stands out in it on top. A **Template** describes a format of your own in a few lines. **Marks** keeps your bookmarks, names, notes, breakpoints and changes in one list.

![The DOS header, the DOS stub and the Rich header of a program, each framed and named inside the hex view](assets/readme/structures.png)

### Pseudocode that knows Windows

- `Space` in the disassembly draws the function as a graph: boxes that lead into each other, green where a branch is taken and red where it is not. Everything works in the boxes as it does in the list, also while a program is stopped. `Shift+Space` does the same for the pseudocode.
- `Tab` in the disassembly shows the function as C. This is Ghidra's decompiler, built into `hexed.exe`.
- It gets everything hexed knows: names, types, prototypes and the PDB. Without a PDB, structures are recognised by how the code walks through them, so a hand-written export lookup reads `exportDirectory->AddressOfNames`.
- Click a part of the text to see its instructions and bytes. Rename with `N`, write a note with `;` and set types with `Y`, and the disassembly uses them too.
- Breakpoints and stepping work in the pseudocode, with live values beside the lines.

![A function that searches an export directory, as pseudocode beside its bytes and instructions, without a PDB](assets/readme/pseudocode.png)

![The same function as a graph: boxes of pseudocode, with green and red lines from each condition to where it leads](assets/readme/graph.png)

### A debugger in the same window

- **Source, disassembly, bytes and variables side by side**, for 64-bit and 32-bit programs. Start `hexed game.exe` in your project folder, like `devenv /debugexe`, and it finds the sources and the PDB.
- **Every part of an instruction can be clicked.** In `mov rcx, [rsp+modHandle]` the name goes to what the variable holds, the brackets to where it lies.
- **Breakpoints** on code, data, whole ranges, exceptions, modules, threads and printed text, with conditions such as `player->health < 5`. They can also just log. While you type a condition, hexed says whether it is true right now.
- **Go back in time.** `Ctrl+F11` records a function so you can step through it in both directions. `W` answers where a value came from.
- **Learn while it runs** marks the code that has run, so a second round shows only what is new.
- **Unpacking.** *Run to new code* stops where a packed program has unpacked itself, and *Open this module as a file* saves the result.

![A C++ program stopped at a breakpoint, with source, disassembly, bytes, variables and calls](assets/readme/debugger.png)

### Classes over live memory, as in ReClass

If you know ReClass.NET, this is the same idea, built into the debugger, the disassembly and the pseudocode.

- **See an object field by field, while the program runs.** `Ctrl+M` opens the classes. What changes glows, and `=` types another value.
- **Work out what it is as you look.** One key makes a number, a fraction, a pointer or a text of unknown bytes, and `N` names them. Beside those that are still unknown stands what they may be: a pointer and what it leads to, a text, a number.
- **Open what something points to.** The menu of a register, a value on the stack, a variable or a part of an instruction opens the object there as a class.
- **Pointers unfold in place.** Press `P` twice, and what one leads to gets a class of its own.
- **Who writes this?** `W` lists the code that writes a field, and how often, while the program runs on.
- **It is all C.** The classes are the types that you can also write by hand. They are kept with the file, and the bytes and the pseudocode use them too. Copy or export them as C, C++, Rust or C#.
- **Bring your ReClass projects.** Drop a `.rcnet` or `.reclass` file on hexed to take its classes in.
- **Look without debugging.** *Open a running program* lists what runs. *Look at it* reads the memory of one, and it does not notice a debugger, since there is none. *Debug it* in the bar attaches one later.

![A player object field by field, with the functions of its table and the player it runs after unfolded in place](assets/readme/classes.png)

### An assistant that asks first

- **It explains and debugs with you.** `Ctrl+Shift+E` explains what is at the cursor. It reads code, sets breakpoints, runs, steps and changes memory and registers, all in the window you are looking at.
- **Bring your own.** It works with any service that speaks OpenAI's Responses or Chat Completions, such as OpenAI, OpenRouter, Ollama and LM Studio, or with the Claude Code you have installed.
- **You decide what it may do.** Allow, ask or never, for each group of tools and for every single one. A bubble shows exactly what will change before it does, and you can say what to do instead.

![The assistant asks in a bubble whether it may write to the memory of a stopped program](assets/readme/assistant.png)

### A fast editor underneath

- Large files open without being loaded whole. Undo has no limit.
- Search for bytes with wildcards, text, numbers and patterns. Compare two files.
- Copy as C, Rust, Python and more. Make signatures, checksums and transforms.
- Names from exports, debug information, C++ symbols, common library functions and hashed API names.

### Yours to arrange

- Drag panes anywhere, pull them into windows of their own, pin them to a place, and zoom each with `Ctrl+scroll`. **Layout** at the right end of the bar has arrangements for everyday work, for code and for debugging, and keeps your own.
- What you need most is in the bar at the top. `Ctrl+P` finds anything else: commands, symbols, types, strings and addresses. The menus of bytes, disassembly, pseudocode and source have the same order. A second set of keys follows x64dbg.
- **Six themes**, each with its own background, movement and type. Mix them, set your own accent, or turn the motion off. They rest when nothing happens.

![The six themes: Horizon, hexed, Filings, Thin section, Draper and Lantern](assets/readme/themes.png)

## Get started

Download the zip from the [latest release](https://github.com/tomicneo/hexed/releases/latest) and unpack it. `hexed.exe` is a single file and needs nothing else. Drop a file on it, start it with file names, or press `Ctrl+O`. It is not signed, so Windows may ask before it starts it for the first time.

| Key | What it does |
|---|---|
| `Ctrl+P` | Find anything: commands, symbols, types, strings, addresses, and functions of libraries such as `kernel32.dll!HeapAlloc` |
| `Ctrl+G` | Go to an offset, an address, also with only the digits that the disassembly shows, or an expression such as `entry+20` |
| `Enter`, `Alt+Left` | Follow what is at the cursor, and come back |
| `Shift+Enter`, or the middle mouse button | Open what is at the cursor in a new tab: from the code, from every list and from *Find anything* |
| `Ctrl+Enter` | Open it beside what is there |
| `Ctrl+PageUp`, `Ctrl+PageDown`, `Ctrl+W` | Go from tab to tab, and close the one in front |
| `Alt+Home` | Go to where the program is stopped |
| `N`, `;`, `M` | Give a name, write a note, set a bookmark |
| `Y`, `U`, `Ctrl+Shift+K` | Read bytes as a type, remove a type you have set, mark structures inside the bytes |
| `X` | Find references to what is at the cursor |
| `Space` | Switch the disassembly between list and graph |
| `Shift+Space` | Switch the pseudocode between text and graph |
| `Tab` | Switch between disassembly and pseudocode |
| `F12` | Show the definition of a type, or the source line of the code |
| `F5`, `F9`, `F10`, `F11` | Run, set a breakpoint, step over, step into |
| `Alt+F10` | Look one stop back |
| `Ctrl+M` | Show the classes |
| `Ctrl+Shift+M`, or `O` in the bytes and the code | Open what is at the cursor as a class, which is kept with the file |
| `Ctrl+L`, `Ctrl+Shift+E` | Show the assistant, let it explain what is at the cursor |
| `=` | Work out an expression, in a file or a stopped program: `rcx+22`, or `[rcx+18] == 64`, which is true or false |
| `F1` | List all keys |

## Good to know

- **Programs really run in the debugger.** Look at malware only in a virtual machine.
- **Nothing is sent without you.** PDB files are looked for on your computer first and downloaded only when you confirm it. Which server is asked, and which folders are searched, is under *Programs* in Preferences.
- **The assistant sends what it looks at** to the service you have chosen: your messages, code, bytes, memory, and names of files and programs. Until you set one up and write to it, it sends nothing. With a model on your own computer everything stays there.
- API keys are stored encrypted for your Windows account. Claude Code signs in by itself, with your account and under Anthropic's terms, and hexed never sees that.
- An assistant can be wrong, and text inside a program can try to talk it into something. Think before you choose *Everything*.
- To debug a program that runs as administrator, start hexed as administrator.
- If hexed is killed while it is attached, its breakpoints stay in the program, which can then crash. Detaching or closing hexed takes them out.
- A program that is only looked at has no breakpoints, registers or steps. Your breakpoints wait until you choose *Debug it*. What you type into its memory is still written into it.
- An object is found again in the next run if its address begins in a module, such as `[game.exe+3010]`. A bare address on the heap is only good for this run.
- A `.rcnet` or `.reclass` file that you drop on hexed is not opened as bytes. With a file or a program open, hexed shows which classes it finds in it and asks before it takes them in. So far this was only tried with files made for its tests and not with real ones of ReClass, so check what comes out.
- Pseudocode is worked out from the code. Where it and the disassembly disagree, the disassembly is right. It has no `try` blocks, but a remark says where exceptions are caught.
- Call stacks of 32-bit programs can miss a call, and variables of optimised C++ code are only as right as the PDB.
- .NET programs and drivers can be read but not debugged as such. There is no debugger for ARM programs.

<details>
<summary><b>Show what you are doing on Discord</b> (off by default)</summary>

<br>

Turn on *Show activity in Discord* under *General* in Preferences. Others then see whether you are viewing, reversing or debugging, what kind of file it is and how large. File names are not sent unless you turn on *Show file names*.

</details>

## Build it yourself

You need [Rust](https://rustup.rs) and the C++ build tools of Visual Studio.

```powershell
cargo build --release
```

To pass the program on, use `build-release.ps1` instead. It keeps the paths of your computer, and with them your user name, out of the exe.

`./run-tests.sh` runs all tests (in Git Bash), and `./run-tests.sh core session` only those groups.

## Licence

Use it, change it and share it for anything that is not commercial, under the [PolyForm Noncommercial License 1.0.0](LICENSE.md). The decompiler and the fonts keep their own licences, named below.

## Credits

- The decompiler is [Ghidra](https://github.com/NationalSecurityAgency/ghidra)'s, translated to Rust (`ghidra-decompiler`, Apache 2.0). Its licence and notice are in [`src/re/decompile`](src/re/decompile) and have to come with every copy of `hexed.exe`. A link under *General* in Preferences copies them.
- The interface is built with [egui](https://github.com/emilk/egui).
- The fonts are [Geist](https://github.com/vercel/geist-font) and [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono), under the licences in [`assets/fonts`](assets/fonts).
