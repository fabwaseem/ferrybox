// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { expect, test } from "vitest";
import type { Delivering } from "@/lib/ipc";
import { broke, deliveryLine } from "./delivery";

const d = (x: Partial<Delivering>) =>
  ({
    kind: "sync",
    stage: "loading",
    files: 40,
    aboard: 12,
    trouble: 0,
    proven: 0,
    before: null,
    after: null,
    ...x,
  }) as Delivering;
const well = { status: 200, ms: 90, well: true, problem: null };
const bad = { status: 500, ms: 90, well: false, problem: "The page answers with error 500." };

test("a delivery says what visitors see", () => {
  expect(deliveryLine(d({}), "Bakery")).toBe("12 of 40 files ready. Visitors of Bakery see no change yet.");
  expect(deliveryLine(d({ trouble: 1 }), "Bakery")).toContain("1 file held up. Visitors of Bakery see no change yet.");
  expect(deliveryLine(d({ stage: "done", proven: 40, before: well, after: well }), "Bakery")).toBe(
    "Live on Bakery. 40 files read back and equal. The page answers well.",
  );
  expect(deliveryLine(d({ stage: "done", proven: 40, before: well, after: bad }), "Bakery")).toBe(
    "The page answers with error 500. It answered well before this delivery.",
  );
  expect(deliveryLine(d({ stage: "done", kind: "undo" }), "Bakery")).toBe("Bakery is back as it was.");
});

test("only a page that worked before counts as broken by the delivery", () => {
  expect(broke({ before: well, after: bad })).toBe(true);
  expect(broke({ before: bad, after: bad })).toBe(false);
  expect(broke({ before: null, after: bad })).toBe(false);
});
