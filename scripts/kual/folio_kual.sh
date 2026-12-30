#!/bin/sh
# KUAL launcher for Folio · 素笺 on Kindle Voyage.
# Install dist/kindle/extensions/folio/ to /mnt/us/extensions/folio/.

set -eu

ACTION="${1:-start}"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
EXT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
FOLIO_DIR="${EXT_DIR}/folio"
BIN_SRC="${SCRIPT_DIR}/folio"
RUN_BIN="/tmp/folio-kual.$$"
BIN_STAGED=0
RC=0
LOG_DIR="${FOLIO_DIR}/logs"
LOG_FILE="${LOG_DIR}/folio.log"
PROBE_FILE="${LOG_DIR}/probe.log"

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

stage_bin() {
    if [ ! -f "${BIN_SRC}" ]; then
        return 1
    fi
    cp -f "${BIN_SRC}" "${RUN_BIN}"
    chmod 755 "${RUN_BIN}"
    BIN_STAGED=1
}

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
    echo "$(date '+%Y-%m-%d %H:%M:%S') [INFO] Folio action=${ACTION} exited rc=${RC}" >> "${LOG_FILE}"
}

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
    # tearing down lab126_gui, so exiting Folio returns to Kindle Home in ~1s.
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

case "${ACTION}" in
    restore)
        killall folio >/dev/null 2>&1 || true
        killall -CONT volumd >/dev/null 2>&1 || true
        killall -CONT awesome >/dev/null 2>&1 || true
        if command -v lipc-set-prop >/dev/null 2>&1; then
            lipc-set-prop com.lab126.pillow disableEnablePillow enable >/dev/null 2>&1 || true
            lipc-set-prop com.lab126.appmgrd start app://com.lab126.booklet.home >/dev/null 2>&1 || true
            lipc-set-prop com.lab126.powerd preventScreenSaver 0 >/dev/null 2>&1 || true
        fi
        if command -v start >/dev/null 2>&1; then
            start lab126_gui >/dev/null 2>&1 || true
        fi
        echo "$(date '+%Y-%m-%d %H:%M:%S') [INFO] restored Kindle GUI" >> "${LOG_FILE}"
        exit 0
        ;;
    probe)
        if ! stage_bin; then
            echo "[ERROR] binary missing: ${BIN_SRC}" > "${PROBE_FILE}"
            exit 1
        fi
        cd "${EXT_DIR}"
        "${RUN_BIN}" --probe | tee "${PROBE_FILE}" || RC=$?
        rm -f "${RUN_BIN}" >/dev/null 2>&1 || true
        exit "${RC}"
        ;;
    voyageros)
        TARGET=""
        for candidate in "/mnt/us/documents/VoyagerOS.sh" "/mnt/us/documents/Readom.sh"; do
            if [ -f "${candidate}" ]; then
                TARGET="${candidate}"
                break
            fi
        done
        if [ -z "${TARGET}" ]; then
            echo "$(date '+%Y-%m-%d %H:%M:%S') [WARN] VoyagerOS.sh / Readom.sh not found in /mnt/us/documents/" >> "${LOG_FILE}"
            echo "未检测到 /mnt/us/documents/VoyagerOS.sh 或 Readom.sh" >&2
            exit 1
        fi
        echo "$(date '+%Y-%m-%d %H:%M:%S') [INFO] handing over to ${TARGET}" >> "${LOG_FILE}"
        exec sh "${TARGET}"
        ;;
    start|transfer)
        if ! stage_bin; then
            RC=1
            echo "$(date '+%Y-%m-%d %H:%M:%S') [ERROR] binary missing: ${BIN_SRC}" >> "${LOG_FILE}"
            exit 1
        fi
        trap cleanup EXIT INT TERM
        {
            echo "=== Folio KUAL launch (${ACTION}) $(date '+%Y-%m-%d %H:%M:%S') ==="
            echo "arch=$(uname -m) kernel=$(uname -r) src=${BIN_SRC} run=${RUN_BIN}"
        } >> "${LOG_FILE}"
        suspend_gui
        cd "${EXT_DIR}"
        if [ "${ACTION}" = "transfer" ]; then
            "${RUN_BIN}" --view transfer >> "${LOG_FILE}" 2>&1 || RC=$?
        else
            "${RUN_BIN}" >> "${LOG_FILE}" 2>&1 || RC=$?
        fi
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
        ;;
    *)
        echo "Usage: $0 {start|transfer|probe|voyageros|restore}" >&2
        exit 2
        ;;
esac
