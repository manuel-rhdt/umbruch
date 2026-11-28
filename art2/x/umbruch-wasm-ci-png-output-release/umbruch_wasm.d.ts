/* tslint:disable */
/* eslint-disable */
/**
 * Called once by the generated glue: a panic in Rust shows up in the browser console with its
 * message instead of as `unreachable`.
 */
export function start(): void;
/**
 * Renders an HTML document to a PDF. It does not throw for a document that cannot be rendered:
 * look at `error` of the result.
 */
export function render(html: string): Rendered;
/**
 * Renders one page of an HTML document (numbered from one) as a PNG at `dpi`, 0 meaning the
 * default of 96. Experimental, like the `--png-page` flag of the executable; it does not throw for
 * a document that cannot be rendered: look at `error` of the result.
 */
export function render_png(html: string, page: number, dpi: number): RenderedPng;
/**
 * What `render` returns: either the PDF, or the reason there is none. `log` holds the warnings
 * in both cases.
 */
export class Rendered {
  private constructor();
  free(): void;
  /**
   * One line per warning.
   */
  readonly log: string;
  /**
   * The PDF, or `undefined` if the document could not be rendered.
   */
  readonly pdf: Uint8Array | undefined;
  /**
   * Why there is no PDF.
   */
  readonly error: string | undefined;
  readonly pages: number;
}
/**
 * What `render_png` returns: the PNG of one page, or the reason there is none. `log` holds the
 * warnings in both cases.
 */
export class RenderedPng {
  private constructor();
  free(): void;
  /**
   * One line per warning.
   */
  readonly log: string;
  /**
   * The PNG, or `undefined` if the page could not be rendered.
   */
  readonly png: Uint8Array | undefined;
  /**
   * Why there is no PNG.
   */
  readonly error: string | undefined;
}

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
  readonly memory: WebAssembly.Memory;
  readonly __wbg_rendered_free: (a: number, b: number) => void;
  readonly __wbg_renderedpng_free: (a: number, b: number) => void;
  readonly render: (a: number, b: number) => number;
  readonly render_png: (a: number, b: number, c: number, d: number) => number;
  readonly rendered_error: (a: number) => [number, number];
  readonly rendered_log: (a: number) => [number, number];
  readonly rendered_pages: (a: number) => number;
  readonly rendered_pdf: (a: number) => [number, number];
  readonly renderedpng_error: (a: number) => [number, number];
  readonly renderedpng_log: (a: number) => [number, number];
  readonly renderedpng_png: (a: number) => [number, number];
  readonly start: () => void;
  readonly __wbindgen_exn_store: (a: number) => void;
  readonly __externref_table_alloc: () => number;
  readonly __wbindgen_export_2: WebAssembly.Table;
  readonly __wbindgen_malloc: (a: number, b: number) => number;
  readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
  readonly __wbindgen_free: (a: number, b: number, c: number) => void;
  readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;
/**
* Instantiates the given `module`, which can either be bytes or
* a precompiled `WebAssembly.Module`.
*
* @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
*
* @returns {InitOutput}
*/
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
* If `module_or_path` is {RequestInfo} or {URL}, makes a request and
* for everything else, calls `WebAssembly.instantiate` directly.
*
* @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
*
* @returns {Promise<InitOutput>}
*/
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
