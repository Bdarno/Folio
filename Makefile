TARGET := armv7-unknown-linux-musleabihf
BIN := target/$(TARGET)/release/folio
DIST_DIR := dist/kindle

.PHONY: check sim sim-presets sim-txt window serve build-kindle verify-kindle package-kindle test-kindle-docker

check:
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings
	cargo clippy --features window --all-targets -- -D warnings
	cargo clippy --target $(TARGET) --no-default-features --features kindle -- -D warnings
	cargo test

sim:
	cargo run -- --preset classic --out target/sim_preview.png

sim-presets:
	cargo run -- --preset classic --font songti --chapter 1 --page 1 --out target/preview_classic.png
	cargo run -- --preset crisp --font songti --chapter 1 --page 1 --out target/preview_crisp.png
	cargo run -- --preset large --font songti --chapter 1 --page 1 --out target/preview_large.png
	cargo run -- --preset classic --font pingfang --chapter 1 --page 1 --out target/preview_pingfang.png
	cargo run -- --preset classic --font songti --chapter 2 --page 1 --out target/preview_mixed_songti.png
	cargo run -- --preset classic --font pingfang --chapter 2 --page 1 --out target/preview_mixed_pingfang.png
	cargo run -- --preset classic --font songti --chapter 3 --page 1 --out target/preview_rich_songti_p1.png
	cargo run -- --preset classic --font songti --chapter 3 --page 2 --out target/preview_rich_songti_p2.png
	cargo run -- --preset classic --font songti --chapter 3 --page 3 --out target/preview_rich_songti_p3.png
	cargo run -- --preset classic --font pingfang --chapter 3 --page 1 --out target/preview_rich_pingfang_p1.png
	cargo run -- --view home --font pingfang --out target/preview_home.png
	cargo run -- --view menu --font songti --out target/preview_menu.png
	cargo run -- --view select --font songti --out target/preview_select.png
	cargo run -- --view toc --font songti --out target/preview_toc.png
	cargo run -- --view highlights --font pingfang --out target/preview_highlights.png
	cargo run -- --view standby --font songti --out target/preview_standby.png
	cargo run -- --view standby --standby-mode cover --font songti --out target/preview_standby_cover.png
	cargo run -- --view transfer --font pingfang --out target/preview_transfer.png

sim-txt:
	cargo run -- --book samples/messy_novel.txt --preset classic --font songti --chapter 2 --page 1 --out target/preview_txt_prologue.png
	cargo run -- --book samples/messy_novel.txt --preset classic --font songti --chapter 3 --page 1 --out target/preview_txt_songti.png
	cargo run -- --book samples/messy_novel.txt --preset classic --font pingfang --chapter 3 --page 1 --out target/preview_txt_pingfang.png

window:
	cargo run --features window -- --window

serve:
	cargo run -- --serve

build-kindle:
	cargo zigbuild --release --target $(TARGET) --no-default-features --features kindle

verify-kindle: build-kindle
	ls -lh $(BIN)
	file $(BIN)

package-kindle: verify-kindle
	rm -rf $(DIST_DIR)
	mkdir -p $(DIST_DIR)/folio/bin $(DIST_DIR)/folio/books $(DIST_DIR)/folio/fonts $(DIST_DIR)/folio/wallpapers $(DIST_DIR)/folio/dicts $(DIST_DIR)/folio/logs
	cp scripts/Folio.sh $(DIST_DIR)/Folio.sh
	chmod +x $(DIST_DIR)/Folio.sh
	cp $(BIN) $(DIST_DIR)/folio/bin/folio
	chmod +x $(DIST_DIR)/folio/bin/folio
	mkdir -p $(DIST_DIR)/extensions/folio/bin $(DIST_DIR)/extensions/folio/folio/books $(DIST_DIR)/extensions/folio/folio/fonts $(DIST_DIR)/extensions/folio/folio/wallpapers $(DIST_DIR)/extensions/folio/folio/dicts $(DIST_DIR)/extensions/folio/folio/logs
	cp scripts/kual/config.xml $(DIST_DIR)/extensions/folio/config.xml
	cp scripts/kual/menu.json $(DIST_DIR)/extensions/folio/menu.json
	cp scripts/kual/folio_kual.sh $(DIST_DIR)/extensions/folio/bin/folio_kual.sh
	chmod +x $(DIST_DIR)/extensions/folio/bin/folio_kual.sh
	cp $(BIN) $(DIST_DIR)/extensions/folio/bin/folio
	chmod +x $(DIST_DIR)/extensions/folio/bin/folio
	find $(DIST_DIR) -maxdepth 4 | sort

test-kindle-docker: build-kindle
	docker run --rm --platform linux/arm/v7 -v "$(CURDIR)/target/$(TARGET)/release:/app:ro" alpine /app/folio --once
