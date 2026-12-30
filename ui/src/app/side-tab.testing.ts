import type { TabHost } from './side-tab.component';

/** For specs: a host with nothing to say. */
export const tabHost: TabHost = {
  statusText: () => '', elapsed: () => null, checks: () => null, quiet: () => null, limitResets: () => null, burners: () => [], finished: () => 0, review: () => null,
  renaming: () => false, rename: () => {}, simState: () => '', simTablet: () => false, railState: (t) => ({ state: t.name, stopped: false }),
};
