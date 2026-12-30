(function () {
  const SCREENS = [
    {
      src: "assets/img/sleep_cartoon.webp",
      isArt: true,
      zh: "屏幕暗下去，纸页亮起来",
      en: "Screen dims, paper lights up"
    },
    {
      src: "assets/img/screen_reader.png",
      isArt: false,
      zh: "纸书排版 · 中西文混排",
      en: "Paper-like CJK typesetting"
    },
    {
      src: "assets/img/screen_home.png",
      isArt: false,
      zh: "克制书架 · 5 键底栏",
      en: "Calm shelf & 5-key dock"
    },
    {
      src: "assets/img/screen_menu.png",
      isArt: false,
      zh: "快捷菜单 · 动画与波形",
      en: "Quick menu & refresh controls"
    },
    {
      src: "assets/img/screen_fonts.png",
      isArt: false,
      zh: "可视化中文选字器",
      en: "Visual font picker"
    },
    {
      src: "assets/img/screen_transfer.png",
      isArt: false,
      zh: "无线伴侣 · 扫码传书",
      en: "QR wireless companion"
    }
  ];

  const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  let currentIndex = 0;

  let lang = localStorage.getItem("folio-lang") === "en" ? "en" : "zh";
  let visualMode = localStorage.getItem("folio-mode") === "eink" ? "eink" : "color";
  document.documentElement.setAttribute("data-mode", visualMode);

  const worldEl = document.getElementById("world");
  const screenImg = document.getElementById("voyage-screen");
  const screenWrap = document.getElementById("voyage-screen-wrap");
  const captionEl = document.getElementById("voyage-caption");
  const modeBtn = document.getElementById("mode-toggle");
  const modeLabel = document.getElementById("mode-label");
  const starBtn = document.getElementById("star-toggle");
  const langBtn = document.getElementById("lang-toggle");
  const motionBtn = document.getElementById("motion-toggle");
  const nextScreenBtn = document.getElementById("screen-next-btn");
  const modeVeil = document.getElementById("mode-veil");
  const sparkBurst = document.getElementById("spark-burst");
  const voyageDevice = document.getElementById("voyage-device");

  const COLOR_PARTICLES = ["#ffd447", "#ff6b4a", "#5ea8ff", "#4cd7a6", "#f472b6", "#c4b5fd"];
  const EINK_PARTICLES = ["#181816", "#4a4a45", "#70706a", "#9e9d96", "#c9c8c2"];

  function spawnSparkBurst(vx, vy, nextMode) {
    if (!sparkBurst || reducedMotion) return;
    const palette = nextMode === "eink" ? EINK_PARTICLES : COLOR_PARTICLES;
    const count = 12;
    const frag = document.createDocumentFragment();
    for (let i = 0; i < count; i++) {
      const dot = document.createElement("span");
      const angle = (Math.PI * 2 * i) / count + (Math.random() - 0.5) * 0.28;
      const dist = 54 + Math.random() * 58;
      const dx = Math.cos(angle) * dist;
      const dy = Math.sin(angle) * dist;
      const size = i % 2 === 0 ? 12 + Math.random() * 6 : 6 + Math.random() * 4;
      dot.className = "burst-dot" + (i % 2 === 0 ? " is-star" : "");
      dot.style.left = vx + "px";
      dot.style.top = vy + "px";
      dot.style.setProperty("--dx", dx.toFixed(1) + "px");
      dot.style.setProperty("--dy", dy.toFixed(1) + "px");
      dot.style.setProperty("--sz", size.toFixed(1) + "px");
      dot.style.setProperty("--rot", (Math.round(Math.random() * 200) - 100) + "deg");
      dot.style.setProperty("--c", palette[i % palette.length]);
      frag.appendChild(dot);
      window.setTimeout(() => dot.remove(), 740);
    }
    sparkBurst.appendChild(frag);
  }

  function updateModeUI() {
    const isEink = visualMode === "eink";
    if (modeBtn) modeBtn.setAttribute("aria-pressed", isEink ? "true" : "false");
    if (modeLabel) {
      modeLabel.textContent = isEink
        ? (lang === "zh" ? "彩色多巴胺" : "Color")
        : (lang === "zh" ? "墨水黑白" : "E-Ink B&W");
    }
    if (starBtn) {
      starBtn.title = isEink
        ? (lang === "zh" ? "点我点亮彩色世界" : "Light up Color mode")
        : (lang === "zh" ? "点我切换 Kindle 墨水黑白" : "Switch to Kindle E-Ink B&W");
    }
  }

  function applyMode(nextMode, originEl, ev) {
    visualMode = nextMode;
    localStorage.setItem("folio-mode", visualMode);

    if (starBtn && !reducedMotion) {
      starBtn.classList.remove("spin");
      void starBtn.offsetWidth;
      starBtn.classList.add("spin");
    }

    if (modeVeil && !reducedMotion) {
      let vx = window.innerWidth * 0.5;
      let vy = 48;
      if (ev && typeof ev.clientX === "number" && (ev.clientX > 0 || ev.clientY > 0)) {
        vx = ev.clientX;
        vy = ev.clientY;
      } else if (originEl) {
        const rect = originEl.getBoundingClientRect();
        vx = rect.left + rect.width / 2;
        vy = rect.top + rect.height / 2;
      }
      modeVeil.style.setProperty("--vx", vx + "px");
      modeVeil.style.setProperty("--vy", vy + "px");
      modeVeil.classList.remove("sweeping", "is-color", "is-eink");
      modeVeil.classList.add(nextMode === "eink" ? "is-eink" : "is-color");
      void modeVeil.offsetWidth;
      modeVeil.classList.add("sweeping");
      spawnSparkBurst(vx, vy, nextMode);
    }

    window.setTimeout(() => {
      document.documentElement.setAttribute("data-mode", visualMode);
      updateModeUI();
    }, reducedMotion ? 0 : 130);
  }

  function updateCaption() {
    if (!captionEl) return;
    const item = SCREENS[currentIndex];
    captionEl.textContent = lang === "zh" ? item.zh : item.en;
  }

  function showScreen(idx) {
    currentIndex = (idx + SCREENS.length) % SCREENS.length;
    const item = SCREENS[currentIndex];
    if (screenWrap && !reducedMotion) {
      screenWrap.classList.remove("flash");
      void screenWrap.offsetWidth;
      screenWrap.classList.add("flash");
    }
    if (screenImg) {
      screenImg.src = item.src;
      screenImg.alt = lang === "zh" ? item.zh : item.en;
      screenImg.classList.toggle("is-art", item.isArt);
    }
    updateCaption();
  }

  function applyLang(nextLang) {
    lang = nextLang;
    document.documentElement.lang = lang === "zh" ? "zh-CN" : "en";
    localStorage.setItem("folio-lang", lang);

    document.querySelectorAll("[data-zh][data-en]").forEach((el) => {
      const text = lang === "zh" ? el.getAttribute("data-zh") : el.getAttribute("data-en");
      if (text !== null) {
        if (el.tagName === "TITLE") document.title = text;
        else el.textContent = text;
      }
    });

    if (langBtn) {
      langBtn.textContent = lang === "zh" ? "EN" : "中";
    }
    updateModeUI();
    updateCaption();
  }

  // Controls
  if (modeBtn) {
    modeBtn.addEventListener("click", (ev) =>
      applyMode(visualMode === "color" ? "eink" : "color", modeBtn, ev)
    );
  }
  if (starBtn) {
    starBtn.addEventListener("click", (ev) =>
      applyMode(visualMode === "color" ? "eink" : "color", starBtn, ev)
    );
  }
  if (langBtn) {
    langBtn.addEventListener("click", () => applyLang(lang === "zh" ? "en" : "zh"));
  }
  if (nextScreenBtn) {
    nextScreenBtn.addEventListener("click", () => showScreen(currentIndex + 1));
  }
  document.querySelectorAll(".pagepress").forEach((btn) => {
    btn.addEventListener("click", () => {
      const dir = Number(btn.getAttribute("data-dir") || "1");
      showScreen(currentIndex + dir);
    });
  });

  // Pause / resume ambient motion
  if (motionBtn && worldEl) {
    motionBtn.addEventListener("click", () => {
      const paused = worldEl.classList.toggle("paused");
      motionBtn.setAttribute("aria-pressed", paused ? "true" : "false");
      motionBtn.textContent = paused ? "▶" : "⏸";
    });
  }

  // Subtle pointer parallax in sky & horizon
  if (worldEl && !reducedMotion && window.matchMedia("(pointer: fine)").matches) {
    const items = Array.from(document.querySelectorAll("[data-parallax]"));
    let raf = 0;
    let tx = 0;
    let ty = 0;
    worldEl.addEventListener("pointermove", (e) => {
      if (worldEl.classList.contains("paused")) return;
      const r = worldEl.getBoundingClientRect();
      tx = (e.clientX - r.left) / r.width - 0.5;
      ty = (e.clientY - r.top) / r.height - 0.5;
      if (!raf) {
        raf = window.requestAnimationFrame(() => {
          items.forEach((el) => {
            const d = Number(el.getAttribute("data-parallax") || "8");
            el.style.transform = `translate3d(${(tx * d).toFixed(1)}px, ${(ty * d).toFixed(1)}px, 0)`;
          });
          raf = 0;
        });
      }
    });
    worldEl.addEventListener("pointerleave", () => {
      items.forEach((el) => { el.style.transform = "translate3d(0, 0, 0)"; });
    });
  }

  // Interactive 3D Kindle Voyage tilt + subtle glass sheen
  if (voyageDevice && !reducedMotion && window.matchMedia("(pointer: fine)").matches) {
    voyageDevice.addEventListener("pointermove", (e) => {
      if (worldEl && worldEl.classList.contains("paused")) return;
      const r = voyageDevice.getBoundingClientRect();
      const px = (e.clientX - r.left) / r.width;
      const py = (e.clientY - r.top) / r.height;
      const rx = (0.5 - py) * 10; // ±5deg
      const ry = (px - 0.5) * 12; // ±6deg
      voyageDevice.classList.add("is-tilting");
      voyageDevice.style.transform = `rotateX(${rx.toFixed(2)}deg) rotateY(${ry.toFixed(2)}deg)`;
      voyageDevice.style.setProperty("--mx", `${(px * 100).toFixed(1)}%`);
      voyageDevice.style.setProperty("--my", `${(py * 100).toFixed(1)}%`);
    });
    voyageDevice.addEventListener("pointerleave", () => {
      voyageDevice.classList.remove("is-tilting");
      voyageDevice.style.transform = "rotateX(0deg) rotateY(0deg)";
    });
  }

  // Slide-over paper sheets (modals)
  function openSheet(id) {
    const el = document.getElementById(id);
    if (el) el.classList.add("open");
  }
  function closeAllSheets() {
    document.querySelectorAll(".sheet-backdrop.open").forEach((el) => el.classList.remove("open"));
  }
  document.querySelectorAll("[data-open-sheet]").forEach((btn) => {
    btn.addEventListener("click", () => openSheet(btn.getAttribute("data-open-sheet")));
  });
  document.querySelectorAll("[data-close-sheet]").forEach((btn) => {
    btn.addEventListener("click", closeAllSheets);
  });
  document.querySelectorAll(".sheet-backdrop").forEach((bg) => {
    bg.addEventListener("click", (e) => {
      if (e.target === bg) closeAllSheets();
    });
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") closeAllSheets();
    if (!document.querySelector(".sheet-backdrop.open")) {
      if (e.key === "ArrowRight") showScreen(currentIndex + 1);
      if (e.key === "ArrowLeft") showScreen(currentIndex - 1);
    }
  });

  // Tabs inside Install sheet
  const tabBtns = Array.from(document.querySelectorAll(".tab-btn"));
  const tabPanels = Array.from(document.querySelectorAll(".tab-panel"));
  tabBtns.forEach((btn) => {
    btn.addEventListener("click", () => {
      const target = btn.getAttribute("data-tab");
      tabBtns.forEach((b) => b.setAttribute("aria-selected", b === btn ? "true" : "false"));
      tabPanels.forEach((p) => { p.hidden = p.id !== target; });
    });
  });

  // Copy buttons
  document.querySelectorAll(".copy-btn").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const pre = btn.parentElement && btn.parentElement.querySelector("pre");
      if (!pre) return;
      try {
        await navigator.clipboard.writeText(pre.textContent || "");
        const prev = btn.textContent;
        btn.textContent = lang === "zh" ? "已复制" : "Copied";
        setTimeout(() => { btn.textContent = prev || (lang === "zh" ? "复制" : "Copy"); }, 1300);
      } catch (_) {}
    });
  });

  applyLang(lang);
})();
