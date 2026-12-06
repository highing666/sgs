import { useEffect } from "react";

import { DraftView } from "./components/DraftView";
import { FinishedPanel } from "./components/FinishedPanel";
import { JoinRoomView } from "./components/JoinRoomView";
import { LobbyView } from "./components/LobbyView";
import { TabletopView } from "./components/TabletopView";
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
    switch (room.phase) {
      case "Lobby":
        return <LobbyView />;
      case "Drafting":
        return <DraftView />;
      case "Playing":
        return <TabletopView />;
      case "Finished":
        return <FinishedPanel />;
    }
  }

  return <JoinRoomView />;
}
