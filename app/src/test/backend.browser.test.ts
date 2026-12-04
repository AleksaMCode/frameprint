// The fake backend itself: it must hand out what the app would, or the
// component tests built on it check the wrong thing.

import { invoke } from "@tauri-apps/api/core";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { FakeBackend } from "./backend";

let backend: FakeBackend;

beforeEach(() => {
  backend = new FakeBackend();
  backend.install();
});

afterEach(() => {
  backend.uninstall();
});

describe("the fake backend", () => {
  it("numbers renders in order, also when the answers are held back", async () => {
    let open = (): void => undefined;
    backend.beginGate = new Promise((resolve) => {
      open = resolve;
    });
    const first = invoke<number>("begin_render");
    const second = invoke<number>("begin_render");
    open();
    expect(await Promise.all([first, second])).toEqual([1, 2]);
    backend.beginGate = null;
    expect(await invoke<number>("begin_render")).toBe(3);
  });
});
