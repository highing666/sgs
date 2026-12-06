import { useEffect } from "react";

import { JoinRoomView } from "./components/JoinRoomView";
import { LobbyView } from "./components/LobbyView";
import { useRoomStore } from "./store/useRoomStore";

export function App() {
  const room = useRoomStore((s) => s.room);
  const myMemberId = useRoomStore((s) => s.myMemberId);
  const fetchHealth = useRoomStore((s) => s.fetchHealth);
  const connect = useRoomStore((s) => s.connect);
  const disconnect = useRoomStore((s) => s.disconnect);

  useEffect(() => {
    void fetchHealth();
    connect();
    return () => {
      disconnect();
    };
  }, [fetchHealth, connect, disconnect]);

  if (room && myMemberId) {
    return <LobbyView />;
  }

  return <JoinRoomView />;
}
