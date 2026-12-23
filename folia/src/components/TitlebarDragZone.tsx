import React from 'react';

export default function TitlebarDragZone({
    active,
}: {
    active: boolean;
}) {
    if (!active) return null;

    return (
        <div
            className="absolute inset-0 pointer-events-auto"
            // Electron/WebView2 CSS drag region (upstream behaviour, unchanged).
            style={{ WebkitAppRegion: 'drag' } as React.CSSProperties}
            // F1-C.1: Tauri reads this attribute (window plugin drag script) for
            // drag and double-click maximize/restore. Bare/“true” = direct clicks
            // on this element only, which is exactly this empty zone.
            data-tauri-drag-region="true"
        />
    );
}
