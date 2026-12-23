# PorofessorPatch

**Removes the ads from [Porofessor](https://porofessor.gg) Standalone.**

| With ads | Without ads |
| --- | --- |
| ![With ads picked](assets/with-ads.png) | ![Without ads picked](assets/without-ads.png) |

## Get started

1. **[Download porofessor-patch.exe](https://github.com/starkayc/PorofessorPatch/releases/latest/download/porofessor-patch.exe)**
2. Open Porofessor once, then quit it from its tray icon
3. Open `porofessor-patch.exe` and pick **Without ads**
4. Open Porofessor

Done. You can close the patcher, the ads stay gone.

## Quick answers

**Windows says "Windows protected your PC"?**
Click **More info**, then **Run anyway**. It shows up because the app isn't signed.

**How do I undo it?**
Quit Porofessor, open the patcher and pick **With ads**.

**It says to quit Porofessor?**
Closing its window isn't enough. Right-click its icon near the clock and quit it there.

**Does it change Porofessor?**
No. It only turns on the premium setting in Porofessor's saved settings.

**How do I switch between light and dark mode?**
Click the poro.

<details>
<summary><b>Nerd stuff</b></summary>

**Terminal:** `porofessor-patch patch`, `restore` or `status`

**Internet:** the patcher never goes online.

**Backup:** your old settings are saved next to the originals. **Show backup** opens them. They hold your account data, so don't share them.

**Tested with:** Porofessor 2.18.7

**Build it yourself** (needs [Rust](https://rustup.rs)): `cargo build --release`

</details>
