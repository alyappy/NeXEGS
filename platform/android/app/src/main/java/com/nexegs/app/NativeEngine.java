package com.nexegs.app;

import android.view.Surface;

public final class NativeEngine {
    static {
        System.loadLibrary("nexegs_mobile");
    }

    public static final int ACTION_SYSTEM_MENU = 1;
    public static final int ACTION_SAVE_MENU = 2;
    public static final int ACTION_LOAD_MENU = 3;
    public static final int ACTION_BACKLOG = 4;
    public static final int ACTION_CONFIG_MENU = 5;
    public static final int ACTION_TOGGLE_AUTO = 6;
    public static final int ACTION_TOGGLE_SKIP = 7;
    public static final int ACTION_TOGGLE_HIDE_WINDOW = 8;
    public static final int ACTION_TOGGLE_CURSOR_MODE = 9;
    public static final int ACTION_QUICK_SAVE = 10;
    public static final int ACTION_QUICK_LOAD = 11;
    public static final int ACTION_RETURN_TITLE = 12;
    public static final int ACTION_CANCEL = 13;
    public static final int ACTION_ADVANCE = 14;

    // NeXAS Touch Panel gesture slots (Config -> TOUCH PANEL)
    public static final int GESTURE_FLICK_UP = 0;
    public static final int GESTURE_FLICK_DOWN = 1;
    public static final int GESTURE_FLICK_LEFT = 2;
    public static final int GESTURE_FLICK_RIGHT = 3;
    public static final int GESTURE_PRESS_AND_TAP = 4;
    public static final int GESTURE_PINCH_IN = 5;
    public static final int GESTURE_PINCH_OUT = 6;
    public static final int GESTURE_ROTATE_RIGHT = 7;
    public static final int GESTURE_ROTATE_LEFT = 8;
    public static final int GESTURE_MULTI_TAP = 9;

    private NativeEngine() {}

    public static native void nativeInit();

    public static native String nativeInspectFolder(String gameDir);

    public static native long nativeCreate(
            String gameDir,
            String saveDir,
            String encoding,
            String scriptPack,
            String renderer,
            boolean cursorMode,
            float cursorSpeed
    );

    public static native void nativeSetSurface(long handle, Surface surface, int width, int height);

    public static native void nativeResize(long handle, int width, int height);

    public static native void nativeDetachSurface(long handle);

    public static native boolean nativeStepAndRender(long handle, float dtMs);

    public static native void nativePointerMove(long handle, float sx, float sy);

    public static native void nativeCursorDelta(long handle, float dx, float dy);

    public static native void nativePointerClick(long handle, float sx, float sy, boolean useCursorPos);

    public static native void nativeRightClick(long handle);

    public static native boolean nativeTouchGesture(long handle, int gestureSlot);

    public static native void nativeTouchHold(long handle, float sx, float sy, boolean useCursorPos);

    public static native boolean nativeTouchHoldBegin(long handle, float sx, float sy, boolean useCursorPos);

    public static native void nativeTouchHoldMove(long handle, float sx, float sy);

    public static native boolean nativeTouchHoldEnd(long handle, float sx, float sy);

    public static native void nativeTouchHoldCancel(long handle);

    public static native void nativeSetMouseDown(long handle, boolean down);

    public static native void nativeWheel(long handle, float deltaY);

    public static native void nativeAction(long handle, int actionId);

    public static native void nativeSetPaused(long handle, boolean paused);

    public static native void nativeSetCursorMode(long handle, boolean cursorMode, float cursorSpeed);

    public static native String nativeGetBackendName(long handle);

    public static native String nativeGetStatusJson(long handle);

    public static native String nativePollTextEditJson(long handle);

    public static native void nativeSubmitTextEdit(long handle, int field, String text);

    public static native void nativeDestroy(long handle);
}
