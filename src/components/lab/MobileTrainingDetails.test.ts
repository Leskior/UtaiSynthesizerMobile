import { expect, it } from "vitest";
import { sampledBusyCores } from "./MobileTrainingDetails";

it("calculates real process CPU usage without clamping multi-core samples", () => {
  expect(sampledBusyCores({ sampledAtMs: 2000, processCpuMs: 1500 }, { sampledAtMs: 3000, processCpuMs: 3750 })).toBe(2.25);
  expect(sampledBusyCores({ sampledAtMs: 2000, processCpuMs: 1500 }, { sampledAtMs: 3000, processCpuMs: 1500 })).toBe(0);
});

it("does not invent CPU usage for unavailable, reset or same-time counters", () => {
  const start = { sampledAtMs: 2000, processCpuMs: 1500 };
  expect(sampledBusyCores(undefined, start)).toBeNull();
  expect(sampledBusyCores(start, { sampledAtMs: 3000, processCpuMs: null })).toBeNull();
  expect(sampledBusyCores(start, { sampledAtMs: 3000, processCpuMs: 100 })).toBeNull();
  expect(sampledBusyCores(start, start)).toBeNull();
});
