package com.nexegs.app;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.Looper;
import android.os.SystemClock;
import android.system.Os;
import android.text.InputFilter;
import android.text.InputType;
import android.text.SpannableString;
import android.text.Spanned;
import android.text.style.ForegroundColorSpan;
import android.text.style.StyleSpan;
import android.view.Choreographer;
import android.view.Gravity;
import android.view.HapticFeedbackConstants;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Runtime activity for NeXEGS on Android.
 * Drives wgpu (Vulkan or OpenGL ES 3.0) and AAudio on a dedicated HandlerThread
 * with Choreographer 60Hz pacing, touch panel gestures, cursor trackpad isolation,
 * and physical mouse/keyboard input.
 */
public class GameActivity extends Activity implements SurfaceHolder.Callback, Choreographer.FrameCallback {
    private SurfaceView surfaceView;
    private HandlerThread engineThread;
    private Handler engineHandler;

    private volatile long engineHandle = 0L;
    private volatile boolean surfaceReady = false;
    private volatile boolean activityPaused = false;
    private volatile boolean textDialogOpen = false;
    private final AtomicBoolean framePending = new AtomicBoolean(false);
    private long lastFrameNanos = 0L;

    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private volatile boolean cursorMode = false;
    private volatile float cursorSpeed = 1.35f;
    private String activeGameDir = "";
    private float downX, downY, lastX, lastY;
    private float totalMoveDist;
    private long downTimeMs;
    private long lastTapUpMs;
    private boolean cursorDragging;
    private int maxPointers;
    private boolean holdFired;
    private float p0StartX, p0StartY, p1StartX, p1StartY;
    private float twoFingerLastY;
    private float twoFingerStartSpan;
    private float twoFingerStartAngle;
    private long pointer2DownMs;
    private boolean twoFingerHandled;

    private final Runnable holdRunnable = () -> {
        if (!cursorMode && maxPointers == 1 && !holdFired && totalMoveDist < dp(18) && engineHandle != 0L) {
            holdFired = true;
            if (surfaceView != null) {
                surfaceView.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS);
            }
            final float hx = downX, hy = downY;
            postEngine(() -> {
                NativeEngine.nativeSetMouseDown(engineHandle, false);
                NativeEngine.nativeTouchHoldBegin(engineHandle, hx, hy, false);
            });
        }
    };

    private LinearLayout utilPills;
    private View menuCircleBtn;
    private TextView modePill;
    private TextView fpsPill;
    private TextView fpsBadge;
    private volatile boolean showFps = false;
    private int fpsFrameCount = 0;
    private long fpsWindowStartNanos = 0L;

    private AudioManager audioManager;
    private AudioFocusRequest focusRequest;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        enterImmersiveMode();
        NativeEngine.nativeInit();

        String gameDir = getIntent().getStringExtra("gameDir");
        String encoding = getIntent().getStringExtra("encoding");
        String renderer = getIntent().getStringExtra("renderer");
        String scriptPack = getIntent().getStringExtra("scriptPack");
        cursorMode = getIntent().getBooleanExtra("cursorMode", false);
        cursorSpeed = getIntent().getFloatExtra("cursorSpeed", 1.35f);
        showFps = getSharedPreferences("nexegs_prefs", MODE_PRIVATE).getBoolean("show_fps", false);

        if (gameDir == null || gameDir.isEmpty()) {
            finish();
            return;
        }
        activeGameDir = gameDir;

        // Keep temporary movie cache in Android app cache, outside the game's Save folder.
        try {
            File movieCache = new File(getCacheDir(), "movies");
            //noinspection ResultOfMethodCallIgnored
            movieCache.mkdirs();
            Os.setenv("NEXAS_CACHE_DIR", movieCache.getAbsolutePath(), true);
        } catch (Exception ignored) {}

        File saveDir = resolveWritableSaveDir(gameDir);

        buildLayout();
        setupAudioFocus();

        engineThread = new HandlerThread("nexegs-engine-thread");
        engineThread.start();
        engineHandler = new Handler(engineThread.getLooper());

        final String fEnc = encoding != null ? encoding : "auto";
        final String fRend = renderer != null ? renderer : "auto";
        final String fPack = scriptPack != null ? scriptPack : "";
        final String fSave = saveDir.getAbsolutePath();

        engineHandler.post(() -> {
            long h = NativeEngine.nativeCreate(gameDir, fSave, fEnc, fPack, fRend, cursorMode, cursorSpeed);
            engineHandle = h;
            if (h == 0L) {
                runOnUiThread(() -> {
                    Toast.makeText(GameActivity.this, "Failed to boot game in NeXEGS.", Toast.LENGTH_LONG).show();
                    finish();
                });
                return;
            }
            runOnUiThread(() -> {
                SurfaceHolder holder = surfaceView.getHolder();
                Surface s = holder.getSurface();
                if (s != null && s.isValid() && surfaceView.getWidth() > 0 && surfaceView.getHeight() > 0) {
                    attachSurfaceOnEngineThread(s, surfaceView.getWidth(), surfaceView.getHeight());
                }
            });
        });
    }

    private File resolveWritableSaveDir(String gameDir) {
        File directSave = new File(gameDir, "Save");
        try {
            File gdir = new File(gameDir);
            File[] children = gdir.listFiles();
            if (children != null) {
                for (File child : children) {
                    if (child.isDirectory() && child.getName().equalsIgnoreCase("save")) {
                        directSave = child;
                        break;
                    }
                }
            }
            if (!directSave.exists()) {
                //noinspection ResultOfMethodCallIgnored
                directSave.mkdirs();
            }
            if (directSave.isDirectory()) {
                File probe = new File(directSave, ".nexegs_write_probe");
                if (probe.createNewFile() || probe.exists()) {
                    //noinspection ResultOfMethodCallIgnored
                    probe.delete();
                    return directSave;
                }
            }
        } catch (Exception ignored) {}

        String safeKey = Integer.toHexString(gameDir.hashCode());
        File fallback = new File(new File(getExternalFilesDir("saves"), "vn_" + safeKey), "Save");
        if (!fallback.exists()) {
            //noinspection ResultOfMethodCallIgnored
            fallback.mkdirs();
        }
        return fallback;
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }

    private GradientDrawable capsuleBg(int fillColor, int strokeColor) {
        GradientDrawable d = new GradientDrawable();
        d.setColor(fillColor);
        d.setCornerRadius(dp(22));
        d.setStroke(dp(1), strokeColor);
        return d;
    }

    private GradientDrawable circleBg(int fillColor, int strokeColor) {
        GradientDrawable d = new GradientDrawable();
        d.setShape(GradientDrawable.OVAL);
        d.setColor(fillColor);
        d.setStroke(dp(1), strokeColor);
        return d;
    }

    private static final class MenuIconView extends View {
        private final Paint linePaint = new Paint(Paint.ANTI_ALIAS_FLAG);

        MenuIconView(Context ctx, float density) {
            super(ctx);
            linePaint.setColor(Color.parseColor("#F2F3F5"));
            linePaint.setStyle(Paint.Style.STROKE);
            linePaint.setStrokeCap(Paint.Cap.ROUND);
            linePaint.setStrokeWidth(Math.max(2f, density * 2.0f));
        }

        @Override
        protected void onDraw(Canvas canvas) {
            super.onDraw(canvas);
            float w = getWidth();
            float h = getHeight();
            float cx = w * 0.5f;
            float cy = h * 0.5f;
            float halfW = w * 0.23f;
            float gap = h * 0.145f;
            canvas.drawLine(cx - halfW, cy - gap, cx + halfW, cy - gap, linePaint);
            canvas.drawLine(cx - halfW, cy, cx + halfW, cy, linePaint);
            canvas.drawLine(cx - halfW, cy + gap, cx + halfW, cy + gap, linePaint);
        }
    }

    private void buildLayout() {
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(Color.BLACK);

        surfaceView = new SurfaceView(this);
        surfaceView.getHolder().addCallback(this);
        surfaceView.setFocusable(true);
        surfaceView.setFocusableInTouchMode(true);
        root.addView(surfaceView, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        // Top-left live FPS readout (non-interactive overlay)
        fpsBadge = new TextView(this);
        fpsBadge.setText("-- FPS");
        fpsBadge.setTextColor(Color.parseColor("#EEF1F5"));
        fpsBadge.setTextSize(12);
        fpsBadge.setTypeface(Typeface.MONOSPACE, Typeface.BOLD);
        fpsBadge.setPadding(dp(10), dp(4), dp(10), dp(4));
        fpsBadge.setBackground(capsuleBg(Color.parseColor("#B816171B"), Color.parseColor("#44FFFFFF")));
        fpsBadge.setVisibility(showFps ? View.VISIBLE : View.GONE);
        fpsBadge.setClickable(false);
        fpsBadge.setFocusable(false);
        FrameLayout.LayoutParams fpsLp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        fpsLp.gravity = Gravity.TOP | Gravity.START;
        fpsLp.setMargins(dp(12), dp(10), 0, 0);
        root.addView(fpsBadge, fpsLp);

        // Bottom-left floating circular button + two standalone stacked pills (no container box)
        LinearLayout hostCol = new LinearLayout(this);
        hostCol.setOrientation(LinearLayout.VERTICAL);
        hostCol.setGravity(Gravity.START | Gravity.BOTTOM);
        hostCol.setClipChildren(false);
        hostCol.setClipToPadding(false);
        FrameLayout.LayoutParams olp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        olp.gravity = Gravity.BOTTOM | Gravity.START;
        olp.setMargins(dp(12), dp(10), dp(10), dp(12));

        utilPills = new LinearLayout(this);
        utilPills.setOrientation(LinearLayout.VERTICAL);
        utilPills.setGravity(Gravity.START);
        utilPills.setClipChildren(false);
        utilPills.setClipToPadding(false);
        utilPills.setVisibility(View.GONE);

        modePill = makeFloatingPill();
        updateModePillLabel();
        modePill.setOnClickListener(v -> {
            cursorMode = !cursorMode;
            mainHandler.removeCallbacks(holdRunnable);
            holdFired = false;
            cursorDragging = false;
            persistCursorMode(cursorMode);
            updateModePillLabel();
            final boolean cm = cursorMode;
            postEngine(() -> {
                if (cm) {
                    NativeEngine.nativeTouchHoldCancel(engineHandle);
                }
                NativeEngine.nativeSetMouseDown(engineHandle, false);
                NativeEngine.nativeSetCursorMode(engineHandle, cm, cursorSpeed);
            });
            hideDrawer();
        });
        LinearLayout.LayoutParams mlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        mlp.bottomMargin = dp(8);
        utilPills.addView(modePill, mlp);

        fpsPill = makeFloatingPill();
        updateFpsPillStyle();
        fpsPill.setOnClickListener(v -> {
            showFps = !showFps;
            fpsFrameCount = 0;
            fpsWindowStartNanos = 0L;
            getSharedPreferences("nexegs_prefs", MODE_PRIVATE)
                    .edit()
                    .putBoolean("show_fps", showFps)
                    .apply();
            if (fpsBadge != null) {
                fpsBadge.setText("-- FPS");
                fpsBadge.setVisibility(showFps ? View.VISIBLE : View.GONE);
            }
            updateFpsPillStyle();
            hideDrawer();
        });
        LinearLayout.LayoutParams flp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        flp.bottomMargin = dp(10);
        utilPills.addView(fpsPill, flp);

        hostCol.addView(utilPills, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        float density = getResources().getDisplayMetrics().density;
        menuCircleBtn = new MenuIconView(this, density);
        menuCircleBtn.setContentDescription("Menu");
        menuCircleBtn.setBackground(circleBg(Color.parseColor("#C81A1C21"), Color.parseColor("#52FFFFFF")));
        menuCircleBtn.setAlpha(0.42f);
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(dp(40), dp(40));
        menuCircleBtn.setLayoutParams(clp);
        menuCircleBtn.setOnClickListener(v -> toggleDrawer());
        hostCol.addView(menuCircleBtn);

        root.addView(hostCol, olp);
        setContentView(root);
    }

    private TextView makeFloatingPill() {
        TextView tv = new TextView(this);
        tv.setTextSize(13);
        tv.setSingleLine(true);
        tv.setGravity(Gravity.CENTER_VERTICAL);
        tv.setPadding(dp(16), dp(9), dp(16), dp(9));
        tv.setBackground(capsuleBg(Color.parseColor("#E01A1C21"), Color.parseColor("#4DFFFFFF")));
        tv.setElevation(dp(4));
        return tv;
    }

    private void updateModePillLabel() {
        if (modePill == null) return;
        String text = "Touch Screen / Cursor";
        SpannableString ss = new SpannableString(text);
        int activeColor = Color.parseColor("#FFFFFF");
        int mutedColor = Color.parseColor("#8A8F99");
        int sepStart = text.indexOf('/');
        ss.setSpan(new ForegroundColorSpan(mutedColor), sepStart - 1, sepStart + 2, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        if (cursorMode) {
            ss.setSpan(new ForegroundColorSpan(mutedColor), 0, sepStart - 1, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            ss.setSpan(new ForegroundColorSpan(activeColor), sepStart + 2, text.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            ss.setSpan(new StyleSpan(Typeface.BOLD), sepStart + 2, text.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        } else {
            ss.setSpan(new ForegroundColorSpan(activeColor), 0, sepStart - 1, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            ss.setSpan(new StyleSpan(Typeface.BOLD), 0, sepStart - 1, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            ss.setSpan(new ForegroundColorSpan(mutedColor), sepStart + 2, text.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        }
        modePill.setText(ss);
    }

    private void updateFpsPillStyle() {
        if (fpsPill == null) return;
        fpsPill.setText(showFps ? "Show FPS  •  ON" : "Show FPS");
        fpsPill.setTextColor(showFps ? Color.parseColor("#E6F7EE") : Color.parseColor("#E8EAEE"));
        fpsPill.setTypeface(null, showFps ? Typeface.BOLD : Typeface.NORMAL);
        fpsPill.setBackground(capsuleBg(
                Color.parseColor(showFps ? "#E61E2A24" : "#E01A1C21"),
                Color.parseColor(showFps ? "#7A6EE7B7" : "#4DFFFFFF")));
    }

    private void toggleDrawer() {
        boolean show = utilPills.getVisibility() != View.VISIBLE;
        utilPills.setVisibility(show ? View.VISIBLE : View.GONE);
        menuCircleBtn.setAlpha(show ? 0.96f : 0.42f);
        if (utilPills.getParent() instanceof View) {
            ((View) utilPills.getParent()).requestLayout();
        }
    }

    private void hideDrawer() {
        utilPills.setVisibility(View.GONE);
        menuCircleBtn.setAlpha(0.42f);
    }

    private void persistCursorMode(boolean enabled) {
        if (activeGameDir == null || activeGameDir.isEmpty()) return;
        try {
            SharedPreferences prefs = getSharedPreferences("nexegs_prefs", MODE_PRIVATE);
            JSONArray arr = new JSONArray(prefs.getString("library_json", "[]"));
            boolean changed = false;
            for (int i = 0; i < arr.length(); i++) {
                JSONObject o = arr.getJSONObject(i);
                if (activeGameDir.equals(o.optString("path"))) {
                    o.put("cursorMode", enabled);
                    changed = true;
                }
            }
            if (changed) {
                prefs.edit().putString("library_json", arr.toString()).apply();
            }
        } catch (Exception ignored) {}
    }

    private void showTextEditDialog(String editJson) {
        try {
            JSONObject obj = new JSONObject(editJson);
            final int field = obj.optInt("field", 0);
            final String title = obj.optString("title", "Player Name");
            final String current = obj.optString("current", "");
            final int maxLen = Math.max(1, obj.optInt("maxLen", 8));

            final EditText input = new EditText(this);
            input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
            input.setSingleLine(true);
            input.setText(current);
            input.setSelection(current.length());
            input.setFilters(new InputFilter[]{new InputFilter.LengthFilter(maxLen)});

            new AlertDialog.Builder(this)
                    .setTitle(title)
                    .setView(input)
                    .setPositiveButton("OK", (dialog, which) -> {
                        final String val = input.getText().toString();
                        textDialogOpen = false;
                        enterImmersiveMode();
                        postEngine(() -> NativeEngine.nativeSubmitTextEdit(engineHandle, field, val));
                    })
                    .setNegativeButton("Cancel", (dialog, which) -> {
                        textDialogOpen = false;
                        enterImmersiveMode();
                    })
                    .setOnCancelListener(dialog -> {
                        textDialogOpen = false;
                        enterImmersiveMode();
                    })
                    .show();
        } catch (Exception e) {
            textDialogOpen = false;
        }
    }

    private void postEngine(Runnable r) {
        if (engineHandler != null) {
            engineHandler.post(() -> {
                if (engineHandle != 0L) {
                    r.run();
                }
            });
        }
    }

    private void attachSurfaceOnEngineThread(Surface surface, int w, int h) {
        if (engineHandler == null) return;
        engineHandler.post(() -> {
            if (engineHandle != 0L && surface != null && surface.isValid()) {
                NativeEngine.nativeSetSurface(engineHandle, surface, w, h);
                surfaceReady = true;
            }
        });
    }

    @Override
    public void surfaceCreated(SurfaceHolder holder) {
        Surface s = holder.getSurface();
        int w = surfaceView.getWidth();
        int h = surfaceView.getHeight();
        if (w > 0 && h > 0) {
            attachSurfaceOnEngineThread(s, w, h);
        }
    }

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        Surface s = holder.getSurface();
        if (!surfaceReady) {
            attachSurfaceOnEngineThread(s, width, height);
        } else {
            postEngine(() -> NativeEngine.nativeResize(engineHandle, width, height));
        }
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        surfaceReady = false;
        if (engineHandler != null && engineHandle != 0L) {
            // Wait until wgpu::Surface is dropped before Android releases ANativeWindow.
            CountDownLatch latch = new CountDownLatch(1);
            engineHandler.post(() -> {
                try {
                    if (engineHandle != 0L) {
                        NativeEngine.nativeDetachSurface(engineHandle);
                    }
                } finally {
                    latch.countDown();
                }
            });
            try {
                latch.await(1500, TimeUnit.MILLISECONDS);
            } catch (InterruptedException ignored) {}
        }
    }

    @Override
    public void doFrame(long frameTimeNanos) {
        if (activityPaused) return;
        Choreographer.getInstance().postFrameCallback(this);

        if (engineHandle == 0L || !surfaceReady) return;
        // Cap frame submissions to ~60Hz on 90/120/144Hz panels to avoid redundant GPU passes.
        if (lastFrameNanos != 0L && (frameTimeNanos - lastFrameNanos) < 14_500_000L) return;
        if (!framePending.compareAndSet(false, true)) return;

        final float dtMs;
        if (lastFrameNanos == 0L) {
            dtMs = 16.67f;
        } else {
            float raw = (frameTimeNanos - lastFrameNanos) / 1_000_000.0f;
            dtMs = Math.max(1.0f, Math.min(100.0f, raw));
        }
        lastFrameNanos = frameTimeNanos;

        engineHandler.post(() -> {
            try {
                if (engineHandle != 0L && surfaceReady) {
                    boolean keepRunning = NativeEngine.nativeStepAndRender(engineHandle, dtMs);
                    if (showFps) {
                        long now = System.nanoTime();
                        if (fpsWindowStartNanos == 0L) {
                            fpsWindowStartNanos = now;
                            fpsFrameCount = 1;
                        } else {
                            fpsFrameCount++;
                            long elapsedNs = now - fpsWindowStartNanos;
                            if (elapsedNs >= 500_000_000L) {
                                final int fps = Math.round(fpsFrameCount * 1_000_000_000.0f / elapsedNs);
                                fpsWindowStartNanos = now;
                                fpsFrameCount = 0;
                                runOnUiThread(() -> {
                                    if (fpsBadge != null && showFps) {
                                        fpsBadge.setText(fps + " FPS");
                                    }
                                });
                            }
                        }
                    }
                    if (!keepRunning) {
                        runOnUiThread(this::finish);
                    } else if (!textDialogOpen) {
                        String editJson = NativeEngine.nativePollTextEditJson(engineHandle);
                        if (editJson != null && !editJson.isEmpty()) {
                            textDialogOpen = true;
                            runOnUiThread(() -> showTextEditDialog(editJson));
                        }
                    }
                }
            } finally {
                framePending.set(false);
            }
        });
    }

    private float pointerSpan(MotionEvent ev) {
        if (ev.getPointerCount() < 2) return 0f;
        float dx = ev.getX(0) - ev.getX(1);
        float dy = ev.getY(0) - ev.getY(1);
        return (float) Math.hypot(dx, dy);
    }

    private float pointerAngleDeg(MotionEvent ev) {
        if (ev.getPointerCount() < 2) return 0f;
        float dx = ev.getX(1) - ev.getX(0);
        float dy = ev.getY(1) - ev.getY(0);
        return (float) Math.toDegrees(Math.atan2(dy, dx));
    }

    private float normalizeAngleDeg(float deg) {
        while (deg > 180f) deg -= 360f;
        while (deg < -180f) deg += 360f;
        return deg;
    }

    @Override
    public boolean onTouchEvent(MotionEvent event) {
        if ((event.getSource() & InputDevice.SOURCE_MOUSE) == InputDevice.SOURCE_MOUSE) {
            int act = event.getActionMasked();
            float x = event.getX();
            float y = event.getY();
            if (act == MotionEvent.ACTION_DOWN) {
                if ((event.getButtonState() & MotionEvent.BUTTON_SECONDARY) != 0) {
                    postEngine(() -> NativeEngine.nativeRightClick(engineHandle));
                } else {
                    postEngine(() -> {
                        NativeEngine.nativeSetMouseDown(engineHandle, true);
                        NativeEngine.nativePointerClick(engineHandle, x, y, false);
                    });
                }
            } else if (act == MotionEvent.ACTION_MOVE) {
                postEngine(() -> NativeEngine.nativePointerMove(engineHandle, x, y));
            } else if (act == MotionEvent.ACTION_UP || act == MotionEvent.ACTION_CANCEL) {
                postEngine(() -> NativeEngine.nativeSetMouseDown(engineHandle, false));
            }
            return true;
        }

        int action = event.getActionMasked();
        int count = event.getPointerCount();
        float tapSlop = dp(18);
        float flickThresh = dp(68);
        float pinchThresh = dp(32);

        switch (action) {
            case MotionEvent.ACTION_DOWN:
                mainHandler.removeCallbacks(holdRunnable);
                if (utilPills.getVisibility() == View.VISIBLE) {
                    hideDrawer();
                }
                downX = lastX = event.getX();
                downY = lastY = event.getY();
                totalMoveDist = 0f;
                downTimeMs = SystemClock.uptimeMillis();
                maxPointers = 1;
                holdFired = false;
                twoFingerHandled = false;
                if (cursorMode) {
                    // Double-tap-and-hold drags sliders in Cursor Mode without triggering touch gestures.
                    cursorDragging = (downTimeMs - lastTapUpMs) < 280L;
                    if (cursorDragging) {
                        postEngine(() -> NativeEngine.nativeSetMouseDown(engineHandle, true));
                    }
                } else {
                    cursorDragging = false;
                    final float sx = downX, sy = downY;
                    postEngine(() -> {
                        NativeEngine.nativePointerMove(engineHandle, sx, sy);
                        NativeEngine.nativeSetMouseDown(engineHandle, true);
                    });
                    mainHandler.postDelayed(holdRunnable, 340L);
                }
                return true;

            case MotionEvent.ACTION_POINTER_DOWN:
                mainHandler.removeCallbacks(holdRunnable);
                if (holdFired) {
                    holdFired = false;
                    postEngine(() -> NativeEngine.nativeTouchHoldCancel(engineHandle));
                }
                if (cursorDragging) {
                    cursorDragging = false;
                    postEngine(() -> NativeEngine.nativeSetMouseDown(engineHandle, false));
                } else if (!cursorMode) {
                    postEngine(() -> NativeEngine.nativeSetMouseDown(engineHandle, false));
                }
                maxPointers = Math.max(maxPointers, count);
                if (count == 2) {
                    p0StartX = event.getX(0);
                    p0StartY = event.getY(0);
                    p1StartX = event.getX(1);
                    p1StartY = event.getY(1);
                    twoFingerLastY = (p0StartY + p1StartY) * 0.5f;
                    twoFingerStartSpan = pointerSpan(event);
                    twoFingerStartAngle = pointerAngleDeg(event);
                    pointer2DownMs = SystemClock.uptimeMillis();
                    twoFingerHandled = false;
                }
                return true;

            case MotionEvent.ACTION_MOVE:
                if (count == 1 && maxPointers == 1) {
                    float x = event.getX();
                    float y = event.getY();
                    float dx = x - lastX;
                    float dy = y - lastY;
                    lastX = x;
                    lastY = y;
                    totalMoveDist += (float) Math.hypot(dx, dy);
                    if (totalMoveDist >= tapSlop) {
                        mainHandler.removeCallbacks(holdRunnable);
                    }
                    if (holdFired) {
                        final float hx = x, hy = y;
                        postEngine(() -> NativeEngine.nativeTouchHoldMove(engineHandle, hx, hy));
                    } else if (cursorMode) {
                        postEngine(() -> NativeEngine.nativeCursorDelta(engineHandle, dx, dy));
                    } else {
                        postEngine(() -> NativeEngine.nativePointerMove(engineHandle, x, y));
                    }
                } else if (count == 2 && !cursorMode) {
                    // Pinch, rotate, and two-finger scroll remain disabled while Cursor Mode is active.
                    float span = pointerSpan(event);
                    float spanDelta = span - twoFingerStartSpan;
                    float angleDelta = normalizeAngleDeg(pointerAngleDeg(event) - twoFingerStartAngle);

                    if (!twoFingerHandled && Math.abs(spanDelta) >= pinchThresh) {
                        twoFingerHandled = true;
                        final int gest = spanDelta < 0
                                ? NativeEngine.GESTURE_PINCH_IN
                                : NativeEngine.GESTURE_PINCH_OUT;
                        postEngine(() -> NativeEngine.nativeTouchGesture(engineHandle, gest));
                        return true;
                    }
                    if (!twoFingerHandled && Math.abs(angleDelta) >= 28f && Math.abs(spanDelta) < dp(28)) {
                        twoFingerHandled = true;
                        final int gest = angleDelta > 0
                                ? NativeEngine.GESTURE_ROTATE_RIGHT
                                : NativeEngine.GESTURE_ROTATE_LEFT;
                        postEngine(() -> NativeEngine.nativeTouchGesture(engineHandle, gest));
                        return true;
                    }
                    float dy0 = event.getY(0) - p0StartY;
                    float dy1 = event.getY(1) - p1StartY;
                    if (dy0 * dy1 > 0f
                            && Math.abs(dy0) >= dp(18)
                            && Math.abs(dy1) >= dp(18)
                            && Math.abs(spanDelta) < dp(24)) {
                        float avgY = (event.getY(0) + event.getY(1)) * 0.5f;
                        float dy = avgY - twoFingerLastY;
                        if (Math.abs(dy) >= dp(22)) {
                            twoFingerLastY = avgY;
                            twoFingerHandled = true;
                            final float wheel = dy > 0 ? 1.0f : -1.0f;
                            postEngine(() -> NativeEngine.nativeWheel(engineHandle, wheel));
                        }
                    }
                }
                return true;

            case MotionEvent.ACTION_POINTER_UP:
                if (!cursorMode && count == 2 && maxPointers == 2 && !twoFingerHandled) {
                    long p2Dur = SystemClock.uptimeMillis() - pointer2DownMs;
                    long holdLead = pointer2DownMs - downTimeMs;
                    if (p2Dur < 380 && holdLead >= 140) {
                        twoFingerHandled = true;
                        postEngine(() -> {
                            if (!NativeEngine.nativeTouchGesture(engineHandle, NativeEngine.GESTURE_PRESS_AND_TAP)) {
                                NativeEngine.nativeRightClick(engineHandle);
                            }
                        });
                    }
                }
                return true;

            case MotionEvent.ACTION_CANCEL:
                mainHandler.removeCallbacks(holdRunnable);
                if (holdFired) {
                    holdFired = false;
                    postEngine(() -> NativeEngine.nativeTouchHoldCancel(engineHandle));
                }
                if (cursorDragging || !cursorMode) {
                    cursorDragging = false;
                    postEngine(() -> NativeEngine.nativeSetMouseDown(engineHandle, false));
                }
                return true;

            case MotionEvent.ACTION_UP:
                mainHandler.removeCallbacks(holdRunnable);
                if (cursorDragging || !cursorMode) {
                    cursorDragging = false;
                    postEngine(() -> NativeEngine.nativeSetMouseDown(engineHandle, false));
                }
                if (holdFired) {
                    holdFired = false;
                    final float endX = event.getX();
                    final float endY = event.getY();
                    postEngine(() -> NativeEngine.nativeTouchHoldEnd(engineHandle, endX, endY));
                    return true;
                }
                long dur = SystemClock.uptimeMillis() - downTimeMs;
                if (maxPointers >= 3) {
                    toggleDrawer();
                } else if (maxPointers == 2 && !twoFingerHandled && dur < 460) {
                    if (cursorMode) {
                        postEngine(() -> NativeEngine.nativeRightClick(engineHandle));
                    } else {
                        postEngine(() -> {
                            if (!NativeEngine.nativeTouchGesture(engineHandle, NativeEngine.GESTURE_PRESS_AND_TAP)
                                    && !NativeEngine.nativeTouchGesture(engineHandle, NativeEngine.GESTURE_MULTI_TAP)) {
                                NativeEngine.nativeRightClick(engineHandle);
                            }
                        });
                    }
                } else if (maxPointers == 1) {
                    float endX = event.getX();
                    float endY = event.getY();
                    float netDx = endX - downX;
                    float netDy = endY - downY;
                    float netDist = (float) Math.hypot(netDx, netDy);

                    if (!cursorMode && netDist >= flickThresh && dur < 380) {
                        final int gest;
                        if (Math.abs(netDy) >= Math.abs(netDx)) {
                            gest = netDy < 0
                                    ? NativeEngine.GESTURE_FLICK_UP
                                    : NativeEngine.GESTURE_FLICK_DOWN;
                        } else {
                            gest = netDx > 0
                                    ? NativeEngine.GESTURE_FLICK_LEFT
                                    : NativeEngine.GESTURE_FLICK_RIGHT;
                        }
                        postEngine(() -> NativeEngine.nativeTouchGesture(engineHandle, gest));
                    } else if (totalMoveDist < tapSlop && dur < 450) {
                        if (cursorMode) {
                            lastTapUpMs = SystemClock.uptimeMillis();
                        }
                        final float sx = endX, sy = endY;
                        final boolean useCursor = cursorMode;
                        postEngine(() -> NativeEngine.nativePointerClick(engineHandle, sx, sy, useCursor));
                    }
                }
                return true;
        }
        return super.onTouchEvent(event);
    }

    @Override
    public boolean onGenericMotionEvent(MotionEvent event) {
        if ((event.getSource() & InputDevice.SOURCE_CLASS_POINTER) != 0) {
            if (event.getActionMasked() == MotionEvent.ACTION_HOVER_MOVE) {
                final float x = event.getX(), y = event.getY();
                postEngine(() -> NativeEngine.nativePointerMove(engineHandle, x, y));
                return true;
            }
            if (event.getActionMasked() == MotionEvent.ACTION_SCROLL) {
                final float vscroll = event.getAxisValue(MotionEvent.AXIS_VSCROLL);
                postEngine(() -> NativeEngine.nativeWheel(engineHandle, vscroll));
                return true;
            }
        }
        return super.onGenericMotionEvent(event);
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (keyCode == KeyEvent.KEYCODE_BACK) {
            postEngine(() -> NativeEngine.nativeRightClick(engineHandle));
            return true;
        }
        if (keyCode == KeyEvent.KEYCODE_ENTER || keyCode == KeyEvent.KEYCODE_SPACE) {
            postEngine(() -> NativeEngine.nativeAction(engineHandle, NativeEngine.ACTION_ADVANCE));
            return true;
        }
        return super.onKeyDown(keyCode, event);
    }

    private void setupAudioFocus() {
        audioManager = (AudioManager) getSystemService(Context.AUDIO_SERVICE);
        if (audioManager == null) return;
        AudioAttributes attrs = new AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_GAME)
                .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                .build();
        focusRequest = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(attrs)
                .setOnAudioFocusChangeListener(change -> {
                    boolean lose = change == AudioManager.AUDIOFOCUS_LOSS
                            || change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT;
                    postEngine(() -> NativeEngine.nativeSetPaused(engineHandle, lose));
                })
                .build();
        audioManager.requestAudioFocus(focusRequest);
    }

    @Override
    protected void onResume() {
        super.onResume();
        enterImmersiveMode();
        activityPaused = false;
        lastFrameNanos = 0L;
        postEngine(() -> NativeEngine.nativeSetPaused(engineHandle, false));
        Choreographer.getInstance().postFrameCallback(this);
    }

    @Override
    protected void onPause() {
        super.onPause();
        mainHandler.removeCallbacks(holdRunnable);
        activityPaused = true;
        Choreographer.getInstance().removeFrameCallback(this);
        postEngine(() -> NativeEngine.nativeSetPaused(engineHandle, true));
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        activityPaused = true;
        Choreographer.getInstance().removeFrameCallback(this);
        if (audioManager != null && focusRequest != null) {
            audioManager.abandonAudioFocusRequest(focusRequest);
        }
        if (engineHandler != null) {
            CountDownLatch latch = new CountDownLatch(1);
            engineHandler.post(() -> {
                try {
                    long h = engineHandle;
                    engineHandle = 0L;
                    if (h != 0L) {
                        NativeEngine.nativeDestroy(h);
                    }
                } finally {
                    latch.countDown();
                }
            });
            try {
                latch.await(2000, TimeUnit.MILLISECONDS);
            } catch (InterruptedException ignored) {}
            engineThread.quitSafely();
        }
    }

    private void enterImmersiveMode() {
        getWindow().getDecorView().setSystemUiVisibility(
                View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                        | View.SYSTEM_UI_FLAG_FULLSCREEN
                        | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                        | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
        );
    }
}
