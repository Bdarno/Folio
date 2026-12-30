(function () {
  const SCREENS = [
    {
      src: "assets/img/screen_reader.png",
      zh: "纸书阅读 · 中西文混排与标点挤压",
      en: "Paper-like Reading · CJK & Latin optical spacing"
    },
    {
      src: "assets/img/screen_home.png",
      zh: "克制书架 · 最近阅读与 5 键底栏",
      en: "Calm Bookshelf · Recent read & 5-key dock"
    },
    {
      src: "assets/img/screen_menu.png",
      zh: "阅读菜单 · 前光、反色、波形与翻页动画开关",
      en: "Quick Menu · Frontlight, invert, waveform & animation"
    },
    {
      src: "assets/img/screen_fonts.png",
      zh: "可视化选字器 · 中文命名与风格说明",
      en: "Visual Font Picker · Localized names & styles"
    },
    {
      src: "assets/img/screen_transfer.png",
      zh: "无线伴侣 · 实时 Wi-Fi 状态与扫码传书",
      en: "Wireless Companion · Live Wi-Fi status & QR upload"
    },
    {
      src: "assets/img/screen_wallpaper.png",
      zh: "休眠美学 · 全屏纯灰阶水墨壁纸",
      en: "Sleep Wallpapers · Full-screen opaque ink art"
    }
  ];

  let currentIndex = 0;
  let lang = "zh";
  const savedLang = localStorage.getItem("folio-lang");
  if (savedLang === "en" || savedLang === "zh") {
    lang = savedLang;
  }

  const savedTheme = localStorage.getItem("folio-theme");
  if (savedTheme === "dark" || savedTheme === "light") {
    document.documentElement.setAttribute("data-theme", savedTheme);
  }

  const screenImg = document.getElementById("voyage-screen");
  const screenWrap = document.getElementById("voyage-screen-wrap");
  const captionEl = document.getElementById("screen-caption");
  const pills = Array.from(document.querySelectorAll(".screen-pill"));
  const langBtn = document.getElementById("lang-toggle");
  const themeBtn = document.getElementById("theme-toggle");

  function applyLang(nextLang) {
    lang = nextLang;
    document.documentElement.lang = lang === "zh" ? "zh-CN" : "en";
    localStorage.setItem("folio-lang", lang);

    document.querySelectorAll("[data-zh][data-en]").forEach((el) => {
      const text = lang === "zh" ? el.getAttribute("data-zh") : el.getAttribute("data-en");
      if (text !== null) {
        if (el.tagName === "TITLE") {
          document.title = text;
        } else {
          el.textContent = text;
        }
      }
    });

    if (langBtn) {
      langBtn.textContent = lang === "zh" ? "EN" : "中";
      langBtn.setAttribute("aria-label", lang === "zh" ? "Switch to English" : "切换为中文");
    }
    updateCaption();
    updateThemeBtn();
  }

  function updateThemeBtn() {
    if (!themeBtn) return;
    const isDark =
      document.documentElement.getAttribute("data-theme") === "dark" ||
      (!document.documentElement.hasAttribute("data-theme") &&
        window.matchMedia("(prefers-color-scheme: dark)").matches);
    themeBtn.textContent = isDark
      ? lang === "zh" ? "日间" : "Light"
      : lang === "zh" ? "夜间" : "Dark";
  }

  function updateCaption() {
    if (!captionEl) return;
    const item = SCREENS[currentIndex];
    captionEl.textContent = lang === "zh" ? item.zh : item.en;
  }

  function showScreen(idx, animate) {
    const next = (idx + SCREENS.length) % SCREENS.length;
    if (next === currentIndex && screenImg && screenImg.getAttribute("src") === SCREENS[next].src) {
      return;
    }
    currentIndex = next;
    const item = SCREENS[currentIndex];

    if (animate && screenWrap) {
      screenWrap.classList.remove("flash");
      void screenWrap.offsetWidth;
      screenWrap.classList.add("flash");
    }

    if (screenImg) {
      screenImg.src = item.src;
      screenImg.alt = lang === "zh" ? item.zh : item.en;
    }
    pills.forEach((pill, i) => {
      pill.setAttribute("aria-pressed", i === currentIndex ? "true" : "false");
    });
    updateCaption();
  }

  pills.forEach((pill) => {
    pill.addEventListener("click", () => {
      const idx = Number(pill.getAttribute("data-index"));
      if (!Number.isNaN(idx)) showScreen(idx, true);
    });
  });

  document.querySelectorAll(".pagepress").forEach((btn) => {
    btn.addEventListener("click", () => {
      const dir = Number(btn.getAttribute("data-dir") || "1");
      showScreen(currentIndex + dir, true);
    });
  });

  const heroSection = document.querySelector(".hero");
  if (heroSection) {
    heroSection.addEventListener("keydown", (e) => {
      if (e.key === "ArrowRight") showScreen(currentIndex + 1, true);
      if (e.key === "ArrowLeft") showScreen(currentIndex - 1, true);
    });
  }

  if (langBtn) {
    langBtn.addEventListener("click", () => applyLang(lang === "zh" ? "en" : "zh"));
  }

  if (themeBtn) {
    themeBtn.addEventListener("click", () => {
      const cur =
        document.documentElement.getAttribute("data-theme") ||
        (window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
      const next = cur === "dark" ? "light" : "dark";
      document.documentElement.setAttribute("data-theme", next);
      localStorage.setItem("folio-theme", next);
      updateThemeBtn();
    });
  }

  // Install method tabs
  const tabBtns = Array.from(document.querySelectorAll(".tab-btn"));
  const tabPanels = Array.from(document.querySelectorAll(".tab-panel"));
  tabBtns.forEach((btn) => {
    btn.addEventListener("click", () => {
      const target = btn.getAttribute("data-tab");
      tabBtns.forEach((b) => b.setAttribute("aria-selected", b === btn ? "true" : "false"));
      tabPanels.forEach((p) => {
        if (p.id === target) {
          p.hidden = false;
        } else {
          p.hidden = true;
        }
      });
    });
  });

  // One-click copy buttons
  document.querySelectorAll(".copy-btn").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const pre = btn.parentElement && btn.parentElement.querySelector("pre");
      if (!pre) return;
      try {
        await navigator.clipboard.writeText(pre.textContent || "");
        const prev = btn.textContent;
        btn.textContent = lang === "zh" ? "已复制" : "Copied";
        setTimeout(() => {
          btn.textContent = prev || (lang === "zh" ? "复制" : "Copy");
        }, 1400);
      } catch (_) {
        btn.textContent = lang === "zh" ? "请手动复制" : "Select & copy";
      }
    });
  });

  applyLang(lang);
})();
