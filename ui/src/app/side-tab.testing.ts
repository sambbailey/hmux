import type { TabHost } from './side-tab.component';

/** For specs: a host with nothing to say. */
export const tabHost: TabHost = {
  statusText: () => '', elapsed: () => null, quiet: () => null, limitResets: () => null, burners: () => [], finished: () => 0, mateColor: () => null,
  renaming: () => false, rename: () => {}, simState: () => '', simTablet: () => false, railState: (t) => ({ state: t.name, stopped: false }),
};
