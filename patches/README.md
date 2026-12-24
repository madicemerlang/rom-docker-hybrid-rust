# 📦 Ragnarok M (LouLx EP5) - Over-The-Air (OTA) Patches

This directory contains the latest pre-built client OTA patches and metadata manifest. When the game client launches, it queries `version.php` / `patch.meta.json` and automatically downloads and unpacks any newer patches over-the-air.

---

## 🚀 Quick Setup (How to Install)

After extracting `server.zip` and `wwwroot.zip` from Hugging Face:

### Method 1: Automated 1-Click (Recommended)
Run from the repository root:
```powershell
python scripts/install_patches.py
```
This automatically copies the client OTA hotpatches to `./web/wwwroot/127.0.0.1/res/` and updates the server tables in `./server/`.

### Method 2: Manual Copy
1. **Client Patches**: Copy `patch.zip`, `patch1.zip`, `patch2.zip`, and `patch.meta.json` into `./web/wwwroot/127.0.0.1/res/`.
2. **Server Tables**: Copy `patches/server_tables/Release/*.txt` into `./server/bin/Release/Lua/Table/`, and `patches/server_tables/Config/*.txt` into `./server/Config/Lua/Table/`.
3. **Server Lua (`CommonFun`)**: Copy `patches/server_lua/CommonFun.txt` and `patches/server_lua/CommonFuns/CommonFun_30_OtherFunc.txt` into both `./server/bin/Release/Lua/` and `./server/Config/Lua/`.
4. **Web Equipment Shop Catalog**: Copy `patches/web/equipment.json` into `./web/wwwroot/game/storage/app/equipment.json` and `./web/wwwroot/game/public/equipment.json`.

This ensures your local `rom-web` OTA server immediately serves the latest version **400119** hotpatches with Multi-Touch support, Auto-Quest Runner, custom pet skills, animations, quest quick-jump, server Lua updates, and the 5,042-item Equipment Shop catalog.

---

## 📋 Patch Catalog & Changelog

| Archive | Version | Size | Description & Contents |
| :--- | :---: | :---: | :--- |
| **`patch.zip` / `patch1.zip`** | `400089` | ~16.5 MB | **Core Quality-of-Life & Bug Fixes**: <br>• **2026 Monthly VIP Card Fix**: Fixes client crash on the month card tab (`Table_MonthCard.lua`).<br>• **Big Cat Store Mock Payments**: Free Big Cat Coins and mock recharge system (`UIViewControllerZenyShop.lua`).<br>• **VIP Mini-Map Radar**: Auto-detects Mini & MVP bosses on the mini-map (`FunctionMonster.lua`). |
| **`patch2.zip`** | **`400119`** | **~29.6 MB** | **All-In-One Overhaul: Multi-Touch, Auto-Quest Runner, Custom Pets & Combat Skills**: <br>• **Android Multi-Touch Support**: `fingerId`-based touch controller + `UICamera.allowMultiTouch` for simultaneous movement & camera/skill input (`Game_Interface_ForCSharp.lua`).<br>• **Auto-Quest Runner**: Automated quest execution (auto-talk NPC, auto-pickup/collect/use, auto-attack mob) integrated into quest UI (`Game_Interface_ForCSharp.lua`, `MainViewTaskQuestPage.lua`, `QuestTraceCell.lua`).<br>• **Complete 28 MVP/Mini-Boss Pets**: Unique egg hatching, 3D monster models, interactive touch events, and avatar option menus (`Table_Pet.lua`, `Table_Pet_FriendLevel.lua`, `SceneProxy.lua`).<br>• **Instant Quest Auto-Complete & Quick Jump**: 0-load screen quest teleporting directly to objectives and interactive dialog (`MainViewTaskQuestPage.lua`, `QuestTraceCell.lua`, `UniqueConfirmView.lua`).<br>• **Verified Combat Skills & Normalized Attack Speed**: Fixed missing VFX/animations (`Table_Skill.lua`) and balanced pet attack speed (`AtkSpd = 1.2`). |
| **`server_lua/`** | Latest | ~1.25 MB | **Server Lua Overrides**: Updated `CommonFun.txt` and `CommonFuns/CommonFun_30_OtherFunc.txt` (removes level-gap EXP and item drop reduction penalties). |
| **`web/equipment.json`** | Latest | ~1.69 MB | **Expanded Equipment Shop Catalog**: **5,042 items** across 11 tabs (`Weapons`, `Off-hand`, `Armor`, `Garment`, `Footgear`, `Accessories`, `Headwear`, `Cards`, `Materials`, `Mounts & Costumes`, `Food & Consumables`) for `rom-web`. |
| **`patch.meta.json`** | Latest | ~500 B | **Version Manifest**: Read by the mobile client on launch to compare current local patch versions against server versions and trigger automatic downloads. |

---

## 🛠️ Rebuilding Patches From Lua Source

All unencrypted, human-readable Lua source files are tracked in `client/patch_lua/`.

To compile, encrypt, and generate a new hotpatch archive:
```powershell
python scripts/build_hotpatch.py patch2.zip --all
```
This will:
1. Extract the base Unity asset bundles from `client/loulx-rom.apk`.
2. Encrypt the modified Lua scripts using the LouLx AES-256-CBC cipher.
3. Repack them into `patch2.zip`, bump the version in `patch.meta.json`, and output the files to `./web/wwwroot/127.0.0.1/res/`.
4. Copy the newly generated `patch2.zip` and `patch.meta.json` into this `patches/` folder to commit and share on GitHub!
