import type { CSSProperties } from "react";
import { Outlet } from "react-router-dom";
import { Sidebar } from "./Sidebar";
import { SidebarProvider, useSidebar } from "./SidebarContext";
import styles from "./AppShell.module.css";

function ShellLayout() {
  const { open, width, isDragging, previewCollapsed } = useSidebar();
  const state = open && !previewCollapsed ? "expanded" : "collapsed";

  return (
    <div
      className={styles.shell}
      data-sidebar-state={state}
      data-sidebar-dragging={isDragging ? "true" : undefined}
      style={{ "--sidebar-width": `${width}px` } as CSSProperties}
    >
      <Sidebar />
      <main className={styles.main}>
        <Outlet />
      </main>
    </div>
  );
}

export function AppShell() {
  return (
    <SidebarProvider>
      <ShellLayout />
    </SidebarProvider>
  );
}
