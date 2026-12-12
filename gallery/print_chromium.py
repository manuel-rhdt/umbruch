"""Print an HTML file using the Chromium bundled with Playwright."""

import argparse
from pathlib import Path

from playwright.sync_api import sync_playwright


def main() -> None:
    parser = argparse.ArgumentParser()
    info = parser.add_mutually_exclusive_group()
    info.add_argument("--version", action="store_true")
    info.add_argument("--executable-path", action="store_true")
    parser.add_argument("--no-javascript", action="store_true", help="print the source with page scripts disabled")
    parser.add_argument("source", type=Path, nargs="?")
    parser.add_argument("output", type=Path, nargs="?")
    args = parser.parse_args()
    if not (args.version or args.executable_path) and (args.source is None or args.output is None):
        parser.error("source and output are required")

    with sync_playwright() as playwright:
        if args.executable_path:
            print(playwright.chromium.executable_path)
            return
        browser = playwright.chromium.launch(channel="chromium")
        try:
            if args.version:
                print(browser.version)
                return
            page = browser.new_page(java_script_enabled=not args.no_javascript)
            page.emulate_media(media="print")
            page.goto(args.source.resolve().as_uri())
            page.evaluate("document.fonts.ready")
            page.pdf(
                path=args.output,
                prefer_css_page_size=True,
                print_background=True,
                display_header_footer=False,
            )
        finally:
            browser.close()


if __name__ == "__main__":
    main()
