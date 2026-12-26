#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Visible status action. CLI staging is explicitly separate.
MODDIR=${0%/*}
echo "Canopy · Btrfs 原生恢复实验"
echo "本模块只处理独立测试卷。系统 /data 保持原格式。"
if [ -f /data/adb/canopy-native-lab/journal.json ];then
  "$MODDIR/controller" native status
else
  echo "尚未初始化，不执行开机恢复。"
fi
