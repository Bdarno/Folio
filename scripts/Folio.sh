#!/bin/sh
# Name: Folio · 素笺
# Author: Folio
# DontUseFBInk
# Folio · 素笺 launcher for Kindle Voyage (Universal Hotfix `sh_integration` / direct `documents/`).
# Copy this script into /mnt/us/documents/Folio.sh. It automatically locates either the KUAL
# install (/mnt/us/extensions/folio/) or a standalone /mnt/us/folio/ layout without touching
# any system partition.

set -eu

BASE_DIR="$(cd "$(dirname "$0")" && pwd)"

if [ -f "/mnt/us/folio/bin/folio" ]; then
    WORK_DIR="/mnt/us"
    FOLIO_DIR="/mnt/us/folio"
    BIN_SRC="/mnt/us/folio/bin/folio"
elif [ -f "/mnt/us/extensions/folio/bin/folio" ]; then
    WORK_DIR="/mnt/us/extensions/folio"
    if [ -d "/mnt/us/folio" ]; then
        FOLIO_DIR="/mnt/us/folio"
    else
        FOLIO_DIR="/mnt/us/extensions/folio/folio"
    fi
    BIN_SRC="/mnt/us/extensions/folio/bin/folio"
else
    WORK_DIR="${BASE_DIR}"
    FOLIO_DIR="${BASE_DIR}/folio"
    BIN_SRC="${FOLIO_DIR}/bin/folio"
fi

LOG_DIR="${FOLIO_DIR}/logs"
LOG_FILE="${LOG_DIR}/folio.log"
RUN_BIN="/tmp/folio.$$"
BIN_STAGED=0
RC=0

mkdir -p "${LOG_DIR}" "${FOLIO_DIR}/books" "${FOLIO_DIR}/fonts" "${FOLIO_DIR}/wallpapers" "${FOLIO_DIR}/dicts"

GUI_STOPPED=0
PILLOW_DISABLED=0
AWESOME_STOPPED=0
VOLUMD_STOPPED=0
IPTABLES_OPENED=0
TRANSFER_PORT="${FOLIO_TRANSFER_PORT:-8088}"
FB_DUMP="/var/tmp/folio-fb.dump"
FB_SAVED=0
SCREENSAVER_LOCKED=0

cleanup() {
    if [ "${BIN_STAGED}" -eq 1 ]; then
        rm -f "${RUN_BIN}" >/dev/null 2>&1 || true
        BIN_STAGED=0
    fi
    if [ "${IPTABLES_OPENED}" -eq 1 ]; then
        iptables -D INPUT -i wlan0 -p tcp --dport "${TRANSFER_PORT}" -j ACCEPT >/dev/null 2>&1 || true
        IPTABLES_OPENED=0
    fi
    if [ "${VOLUMD_STOPPED}" -eq 1 ]; then
        killall -CONT volumd >/dev/null 2>&1 || true
        VOLUMD_STOPPED=0
    fi
    if [ "${AWESOME_STOPPED}" -eq 1 ]; then
        killall -CONT awesome >/dev/null 2>&1 || true
        AWESOME_STOPPED=0
    fi
    if [ "${FB_SAVED}" -eq 1 ]; then
        cat "${FB_DUMP}" > /dev/fb0 2>/dev/null || true
        rm -f "${FB_DUMP}" >/dev/null 2>&1 || true
        FB_SAVED=0
    fi
    if [ "${PILLOW_DISABLED}" -eq 1 ]; then
        if command -v lipc-set-prop >/dev/null 2>&1; then
            lipc-set-prop com.lab126.pillow disableEnablePillow enable >/dev/null 2>&1 || true
            lipc-set-prop com.lab126.appmgrd start app://com.lab126.booklet.home >/dev/null 2>&1 || true
        fi
        PILLOW_DISABLED=0
    fi
    if [ "${GUI_STOPPED}" -eq 1 ]; then
        if command -v start >/dev/null 2>&1; then
            start lab126_gui >/dev/null 2>&1 || true
        fi
        GUI_STOPPED=0
    fi
    if [ "${SCREENSAVER_LOCKED}" -eq 1 ]; then
        if command -v lipc-set-prop >/dev/null 2>&1; then
            lipc-set-prop com.lab126.powerd preventScreenSaver 0 >/dev/null 2>&1 || true
        fi
        SCREENSAVER_LOCKED=0
    fi
    echo "$(date '+%Y-%m-%d %H:%M:%S') [INFO] Folio exited rc=${RC}" >> "${LOG_FILE}"
}
trap cleanup EXIT INT TERM

suspend_gui() {
    if command -v iptables >/dev/null 2>&1; then
        if ! iptables -L INPUT -n 2>/dev/null | grep -q "dpt:${TRANSFER_PORT}"; then
            if iptables -I INPUT 1 -i wlan0 -p tcp --dport "${TRANSFER_PORT}" -j ACCEPT >/dev/null 2>&1; then
                IPTABLES_OPENED=1
            fi
        fi
    fi
    if command -v lipc-set-prop >/dev/null 2>&1; then
        lipc-set-prop com.lab126.powerd preventScreenSaver 1 >/dev/null 2>&1 || true
        SCREENSAVER_LOCKED=1
    fi
    if [ "${FOLIO_KEEP_GUI:-0}" = "1" ]; then
        return 0
    fi
    if [ "${FOLIO_STOP_FRAMEWORK:-0}" = "1" ]; then
        if command -v stop >/dev/null 2>&1; then
            stop lab126_gui >/dev/null 2>&1 || true
            GUI_STOPPED=1
        fi
        return 0
    fi
    # Fast suspend mode (KOReader-style): pause awesome WM and hide pillow without
    # tearing down lab126_gui, so exiting Folio returns to Kindle Home in ~1s with
    # no tree/progress-bar splash screen.
    if [ -r /dev/fb0 ] && cat /dev/fb0 > "${FB_DUMP}" 2>/dev/null; then
        FB_SAVED=1
    fi
    if command -v lipc-set-prop >/dev/null 2>&1; then
        if lipc-set-prop com.lab126.pillow disableEnablePillow disable >/dev/null 2>&1; then
            PILLOW_DISABLED=1
        fi
    fi
    if pidof awesome >/dev/null 2>&1; then
        if killall -STOP awesome >/dev/null 2>&1; then
            AWESOME_STOPPED=1
        fi
    fi
    if pidof volumd >/dev/null 2>&1; then
        if killall -STOP volumd >/dev/null 2>&1; then
            VOLUMD_STOPPED=1
        fi
    fi
}

if [ ! -f "${BIN_SRC}" ]; then
    RC=1
    echo "$(date '+%Y-%m-%d %H:%M:%S') [ERROR] binary missing: ${BIN_SRC}" >> "${LOG_FILE}"
    exit 1
fi

# Stage binary into /tmp so FAT32/noexec mounts under /mnt/us never block execution.
cp -f "${BIN_SRC}" "${RUN_BIN}"
chmod 755 "${RUN_BIN}"
BIN_STAGED=1

{
    echo "=== Folio launch $(date '+%Y-%m-%d %H:%M:%S') ==="
    echo "device=kindle-voyage arch=$(uname -m) kernel=$(uname -r) src=${BIN_SRC} run=${RUN_BIN}"
} >> "${LOG_FILE}"

suspend_gui
cd "${WORK_DIR}"
"${RUN_BIN}" >> "${LOG_FILE}" 2>&1 || RC=$?
if [ "${RC}" -eq 42 ]; then
    TARGET=""
    for candidate in "/mnt/us/documents/VoyagerOS.sh" "/mnt/us/documents/Readom.sh"; do
        if [ -f "${candidate}" ]; then
            TARGET="${candidate}"
            break
        fi
    done
    if [ -n "${TARGET}" ]; then
        rm -f "${RUN_BIN}" >/dev/null 2>&1 || true
        BIN_STAGED=0
        if [ "${VOLUMD_STOPPED}" -eq 1 ]; then
            killall -CONT volumd >/dev/null 2>&1 || true
            VOLUMD_STOPPED=0
        fi
        echo "$(date '+%Y-%m-%d %H:%M:%S') [INFO] direct handoff to ${TARGET}" >> "${LOG_FILE}"
        RC=0
        sh "${TARGET}" || RC=$?
        # If VoyagerOS.sh succeeds it kexec-boots Android; if it aborts (e.g. USB connected),
        # cleanup() automatically restores awesome/pillow (or lab126_gui in legacy stop mode).
        echo "$(date '+%Y-%m-%d %H:%M:%S') [INFO] handoff returned rc=${RC}; restoring GUI" >> "${LOG_FILE}"
    fi
fi
exit "${RC}"
