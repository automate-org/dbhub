#!/usr/bin/env bash
# 将 DBHub 安装到当前用户的桌面环境（Linux）
#
# 用法：
#   ./packaging/install-desktop.sh              # 构建 release 并安装
#   SKIP_BUILD=1 ./packaging/install-desktop.sh # 跳过构建，安装已有的产物
#
# 可通过环境变量覆盖安装位置：
#   DBHUB_BIN_DIR      二进制目录（默认 ~/bin）
#   XDG_DATA_HOME      数据目录（默认 ~/.local/share，用于图标与菜单项）
#   DBHUB_DESKTOP_DIR  桌面目录（默认 ~/Desktop）

set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="${DBHUB_BIN_DIR:-$HOME/bin}"
DATA_ROOT="${XDG_DATA_HOME:-$HOME/.local/share}"
APP_DIR="$DATA_ROOT/applications"
ICON_ROOT="$DATA_ROOT/icons/hicolor"
DESKTOP_DIR="${DBHUB_DESKTOP_DIR:-$HOME/Desktop}"

if [[ "${SKIP_BUILD:-0}" != "1" ]]; then
  (cd "$REPO_DIR" && cargo build --release)
fi

BIN_SRC="$REPO_DIR/target/release/dbhub"
if [[ ! -x "$BIN_SRC" ]]; then
  echo "未找到可执行文件：$BIN_SRC，请先执行 cargo build --release" >&2
  exit 1
fi

install -Dm0755 "$BIN_SRC" "$BIN_DIR/dbhub"
echo "已安装二进制：$BIN_DIR/dbhub"

for size in 32 48 64 128 256; do
  install -Dm0644 "$REPO_DIR/assets/dbhub-$size.png" \
    "$ICON_ROOT/${size}x${size}/apps/dbhub.png"
done
install -Dm0644 "$REPO_DIR/assets/dbhub.svg" "$ICON_ROOT/scalable/apps/dbhub.svg"
echo "已安装图标：$ICON_ROOT/<尺寸>/apps/dbhub.png"

# 生成桌面启动器，把 Exec / Icon 指向实际安装路径
TEMPLATE="$REPO_DIR/packaging/dbhub.desktop"
DESKTOP_FILE="$(mktemp)"
sed -e "s|^Exec=.*|Exec=$BIN_DIR/dbhub|" \
    -e "s|^Icon=.*|Icon=$ICON_ROOT/256x256/apps/dbhub.png|" \
    "$TEMPLATE" > "$DESKTOP_FILE"

install -Dm0644 "$DESKTOP_FILE" "$APP_DIR/dbhub.desktop"
echo "已安装菜单项：$APP_DIR/dbhub.desktop"

if [[ -d "$DESKTOP_DIR" ]]; then
  install -Dm0755 "$DESKTOP_FILE" "$DESKTOP_DIR/dbhub.desktop"
  # 让 KDE/GNOME 信任该启动器（不支持的桌面环境会失败，忽略即可）
  gio set "$DESKTOP_DIR/dbhub.desktop" metadata::trusted true >/dev/null 2>&1 || true
  echo "已安装桌面图标：$DESKTOP_DIR/dbhub.desktop"
fi

rm -f "$DESKTOP_FILE"

# 刷新桌面数据库与图标缓存
command -v update-desktop-database >/dev/null 2>&1 && \
  update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true
command -v gtk-update-icon-cache >/dev/null 2>&1 && \
  gtk-update-icon-cache -q -f -t "$ICON_ROOT" >/dev/null 2>&1 || true
command -v kbuildsycoca6 >/dev/null 2>&1 && \
  kbuildsycoca6 --noincremental >/dev/null 2>&1 || true

echo "完成。可从应用菜单或桌面图标启动 DBHub。"
