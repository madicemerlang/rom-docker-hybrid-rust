#!/usr/bin/env python3
"""
install_patches.py
One-click installer to apply client OTA patches, server tables, server Lua scripts,
and the updated Web Equipment Shop catalog.

Usage:
    python scripts/install_patches.py
"""

import os
import shutil


def copy_tree_files(src_dir: str, dst_dir: str, label: str) -> int:
    copied = 0
    for root_dir, _, files in os.walk(src_dir):
        rel_dir = os.path.relpath(root_dir, src_dir)
        target_dir = dst_dir if rel_dir == "." else os.path.join(dst_dir, rel_dir)
        os.makedirs(target_dir, exist_ok=True)
        for fname in sorted(files):
            src = os.path.join(root_dir, fname)
            dst = os.path.join(target_dir, fname)
            shutil.copy2(src, dst)
            rel_file = fname if rel_dir == "." else os.path.join(rel_dir, fname)
            print(f"  [+] {label}: {rel_file} ({os.path.getsize(dst):,} bytes)")
            copied += 1
    return copied


def main():
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    patches_dir = os.path.join(root, "patches")
    res_dir = os.path.join(root, "web", "wwwroot", "127.0.0.1", "res")
    server_release_lua = os.path.join(root, "server", "bin", "Release", "Lua")
    server_config_lua = os.path.join(root, "server", "Config", "Lua")
    server_release_table = os.path.join(server_release_lua, "Table")
    server_config_table = os.path.join(server_config_lua, "Table")

    print("============================================================")
    print("    Ragnarok M - Hybrid Rust EP5 Patch Installer            ")
    print("============================================================")

    # 1. Install Client OTA Patches (Multi-Touch, Auto-Quest, Pets, QoL)
    if os.path.exists(res_dir):
        print(f"\n[*] 1/4: Installing client OTA patches -> {res_dir}")
        for f in sorted(os.listdir(patches_dir)):
            if f.endswith(".zip") or f == "patch.meta.json":
                src = os.path.join(patches_dir, f)
                dst = os.path.join(res_dir, f)
                shutil.copy2(src, dst)
                print(f"  [+] Copied {f} ({os.path.getsize(dst):,} bytes)")
    else:
        print(f"\n[!] Notice: {res_dir} not found yet. Extract wwwroot.zip first.")

    # 2. Install Server Tables (Pet AI, Skills, Normalized Attack Speed)
    server_tables_dir = os.path.join(patches_dir, "server_tables")
    if os.path.exists(server_tables_dir):
        print("\n[*] 2/4: Installing server tables (Pet AI, Skills, Attack Speeds)...")
        release_src = os.path.join(server_tables_dir, "Release")
        config_src = os.path.join(server_tables_dir, "Config")

        if os.path.exists(server_release_table) and os.path.exists(release_src):
            copy_tree_files(release_src, server_release_table, "Release Table")
        if os.path.exists(server_config_table) and os.path.exists(config_src):
            copy_tree_files(config_src, server_config_table, "Config Table")

    # 3. Install Server Lua Scripts (CommonFun, CommonFun_30_OtherFunc)
    server_lua_dir = os.path.join(patches_dir, "server_lua")
    if os.path.exists(server_lua_dir):
        print("\n[*] 3/4: Installing server Lua scripts (CommonFun)...")
        if os.path.exists(server_release_lua):
            copy_tree_files(server_lua_dir, server_release_lua, "Release Lua")
        if os.path.exists(server_config_lua):
            copy_tree_files(server_lua_dir, server_config_lua, "Config Lua")

    # 4. Install Web Equipment Shop Catalog (equipment.json)
    web_equip_src = os.path.join(patches_dir, "web", "equipment.json")
    if os.path.exists(web_equip_src):
        print("\n[*] 4/4: Installing Web Equipment Shop catalog (equipment.json)...")
        targets = [
            os.path.join(root, "web", "wwwroot", "game", "storage", "app", "equipment.json"),
            os.path.join(root, "web", "wwwroot", "game", "public", "equipment.json"),
        ]
        for dst in targets:
            os.makedirs(os.path.dirname(dst), exist_ok=True)
            shutil.copy2(web_equip_src, dst)
            rel_dst = os.path.relpath(dst, root)
            print(f"  [+] Web Catalog: {rel_dst} ({os.path.getsize(dst):,} bytes)")

    print("\n[OK] All patches installed successfully!")
    print("     If the stack is already running, restart game & web containers:")
    print("     docker restart rom-game-hybrid rom-web-hybrid\n")


if __name__ == "__main__":
    main()
