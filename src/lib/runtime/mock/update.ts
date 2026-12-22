import type { AppUpdateInfo } from "../../../bindings";
import { commandError } from "../../errors";
import type { MockFaults } from "./faults";

/** Version the mock pretends to be running; mirrors package.json. */
const CURRENT_VERSION = "0.4.0";
/** Version returned when the `available` fixture is on. */
const NEXT_VERSION = "0.4.1";

/**
 * In-memory mirror of the v2.3 update check.
 *
 * Nothing here touches the network, the filesystem or storage: `appCheckUpdate`
 * only returns fixture metadata and `appOpenReleasePage` reports success without
 * launching a browser. The real backend is the only place that contacts GitHub
 * or the operating system.
 */
export function createUpdate(faults: () => MockFaults) {
  const view = (): AppUpdateInfo => {
    const mode = faults().update;
    if (mode === "unavailable") {
      throw commandError("unavailable", true);
    }
    if (mode === "available") {
      return {
        currentVersion: CURRENT_VERSION,
        status: "updateAvailable",
        latestVersion: NEXT_VERSION,
        releaseName: `Signet v${NEXT_VERSION}`,
        releaseNotes: "模拟发布说明：修复若干问题并改进稳定性。\n仅用于界面演示，未联网。",
        publishedAt: "2026-12-17T08:00:00.000Z",
      };
    }
    return {
      currentVersion: CURRENT_VERSION,
      status: "upToDate",
      latestVersion: CURRENT_VERSION,
      releaseName: `Signet v${CURRENT_VERSION}`,
      releaseNotes: null,
      publishedAt: "2026-12-16T08:00:00.000Z",
    };
  };

  return {
    dispose() {},
    commands: {
      appCheckUpdate: async () => view(),
      // The mock has no browser: report success without opening anything.
      appOpenReleasePage: async () => null,
    },
  };
}

export type MockUpdate = ReturnType<typeof createUpdate>;
