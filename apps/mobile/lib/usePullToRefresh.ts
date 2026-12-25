import { useState } from "react";

/** `refreshing` and `onRefresh` of a list. It turns only while the user's own pull is being answered: a refetch
 * behind the scenes (after a save, on a tab that is not shown) left iOS's spinner standing above the list. */
export function usePullToRefresh(refetch: () => unknown) {
  const [refreshing, setRefreshing] = useState(false);
  const onRefresh = () => {
    setRefreshing(true);
    const done = () => setRefreshing(false);
    void Promise.resolve(refetch()).then(done, done);
  };
  return { refreshing, onRefresh };
}
