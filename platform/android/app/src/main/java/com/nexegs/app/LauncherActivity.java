package com.nexegs.app;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.res.ColorStateList;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.provider.Settings;
import android.text.TextUtils;
import android.view.DisplayCutout;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.ArrayAdapter;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.ImageButton;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.SeekBar;
import android.widget.Spinner;
import android.widget.Switch;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.Locale;

/**
 * Landscape two-pane launcher for NeXEGS.
 * Left pane: saved library entries with Play, Settings, and Remove buttons.
 * Right pane: directory browser with parent navigation, Scan, and Add & Launch.
 */
public class LauncherActivity extends Activity {
    private static final String PREFS = "nexegs_prefs";
    private static final String KEY_LIBRARY = "library_json";
    private static final String KEY_LAST_DIR = "last_browse_dir";
    private static final int REQ_STORAGE = 1001;

    private static final int COL_BG = Color.parseColor("#121214");
    private static final int COL_LEFT_BG = Color.parseColor("#161619");
    private static final int COL_CARD = Color.parseColor("#1E1E22");
    private static final int COL_ROW_HOVER = Color.parseColor("#1A1A1E");
    private static final int COL_BTN_NEUTRAL = Color.parseColor("#2A2A30");
    private static final int COL_BTN_PRIMARY = Color.parseColor("#EDEDEF");
    private static final int COL_BTN_PRIMARY_TEXT = Color.parseColor("#121214");
    private static final int COL_BORDER = Color.parseColor("#2E2E35");
    private static final int COL_DIVIDER = Color.parseColor("#2A2A30");
    private static final int COL_TEXT_PRIMARY = Color.parseColor("#F0F0F3");
    private static final int COL_TEXT_SECONDARY = Color.parseColor("#90909B");
    private static final int COL_TEXT_MUTED = Color.parseColor("#64646F");
    private static final int COL_TEXT_DANGER = Color.parseColor("#D98287");
    private static final int COL_RIPPLE_LIGHT = Color.parseColor("#24FFFFFF");
    private static final int COL_RIPPLE_DARK = Color.parseColor("#24000000");

    private static final String[] ENCODING_IDS = {
            "auto", "sjis", "utf8", "gbk", "big5", "cp949", "cp1252", "cp1251", "eucjp"
    };
    private static final String[] ENCODING_LABELS = {
            "Auto Detect",
            "Shift-JIS (CP932 / Japanese)",
            "UTF-8 (.datu8 / .binu8)",
            "GBK (Simplified Chinese)",
            "Big5 (Traditional Chinese)",
            "CP949 (Korean)",
            "Windows-1252 (Latin / EN / ID)",
            "Windows-1251 (Cyrillic)",
            "EUC-JP"
    };

    private static final String[] RENDERER_IDS = {
            "auto", "vulkan", "opengl"
    };
    private static final String[] RENDERER_LABELS = {
            "Auto (Vulkan / OpenGL ES)",
            "Vulkan",
            "OpenGL ES 3.0"
    };

    private LinearLayout rootShell;
    private LinearLayout libraryContainer;
    private LinearLayout browserContainer;
    private TextView pathHeader;
    private ImageButton backBtn;
    private Button addLaunchBtn;
    private View permBanner;
    private File currentDir;
    private boolean currentDirIsNexas = false;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        enterImmersiveMode();
        NativeEngine.nativeInit();

        String savedDir = getSharedPreferences(PREFS, MODE_PRIVATE)
                .getString(KEY_LAST_DIR, Environment.getExternalStorageDirectory().getAbsolutePath());
        currentDir = new File(savedDir);
        if (!currentDir.exists() || !currentDir.isDirectory()) {
            currentDir = Environment.getExternalStorageDirectory();
        }

        buildUi();
        refreshAll();
    }

    @Override
    protected void onResume() {
        super.onResume();
        enterImmersiveMode();
        refreshAll();
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) {
            enterImmersiveMode();
        }
    }

    @Override
    public void onBackPressed() {
        File parent = currentDir != null ? currentDir.getParentFile() : null;
        File extRoot = Environment.getExternalStorageDirectory();
        if (parent != null && parent.canRead()
                && !currentDir.getAbsolutePath().equals(extRoot.getAbsolutePath())) {
            currentDir = parent;
            saveLastDir();
            refreshBrowser();
            return;
        }
        super.onBackPressed();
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

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }

    private float dpf(float v) {
        return v * getResources().getDisplayMetrics().density;
    }

    private Typeface sansMedium() {
        return Typeface.create("sans-serif-medium", Typeface.NORMAL);
    }

    private GradientDrawable roundedBg(int color, int radiusDp, int strokeColor, int strokePx) {
        GradientDrawable d = new GradientDrawable();
        d.setColor(color);
        d.setCornerRadius(dp(radiusDp));
        if (strokeColor != 0 && strokePx > 0) {
            d.setStroke(strokePx, strokeColor);
        }
        return d;
    }

    private Drawable rippleRounded(int color, int radiusDp, int strokeColor, int strokePx, int rippleColor) {
        GradientDrawable content = roundedBg(color, radiusDp, strokeColor, strokePx);
        GradientDrawable mask = roundedBg(Color.WHITE, radiusDp, 0, 0);
        return new RippleDrawable(ColorStateList.valueOf(rippleColor), content, mask);
    }

    private Drawable makeBackChevronDrawable(int color) {
        return new Drawable() {
            private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
            private final Path path = new Path();
            {
                paint.setStyle(Paint.Style.STROKE);
                paint.setStrokeCap(Paint.Cap.ROUND);
                paint.setStrokeJoin(Paint.Join.ROUND);
                paint.setStrokeWidth(dpf(2.0f));
                paint.setColor(color);
            }
            @Override
            public void draw(Canvas canvas) {
                Rect b = getBounds();
                float cx = b.exactCenterX();
                float cy = b.exactCenterY();
                float dx = dpf(4.5f);
                float dy = dpf(7.5f);
                path.reset();
                path.moveTo(cx + dx, cy - dy);
                path.lineTo(cx - dx, cy);
                path.lineTo(cx + dx, cy + dy);
                canvas.drawPath(path, paint);
            }
            @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); }
            @Override public void setColorFilter(ColorFilter cf) { paint.setColorFilter(cf); }
            @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
        };
    }

    private Drawable makeFolderIconDrawable(int color, boolean filled) {
        return new Drawable() {
            private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
            private final Path path = new Path();
            {
                paint.setColor(color);
                paint.setStyle(filled ? Paint.Style.FILL : Paint.Style.STROKE);
                paint.setStrokeWidth(dpf(1.5f));
                paint.setStrokeJoin(Paint.Join.ROUND);
            }
            @Override
            public void draw(Canvas canvas) {
                Rect b = getBounds();
                float w = b.width();
                float h = b.height();
                float l = b.left + w * 0.10f;
                float t = b.top + h * 0.18f;
                float r = b.left + w * 0.90f;
                float bot = b.top + h * 0.84f;
                float tabR = b.left + w * 0.44f;
                float bodyT = b.top + h * 0.30f;
                path.reset();
                path.moveTo(l, bodyT);
                path.lineTo(l, t);
                path.lineTo(tabR, t);
                path.lineTo(tabR + w * 0.08f, bodyT);
                path.lineTo(r, bodyT);
                path.lineTo(r, bot);
                path.lineTo(l, bot);
                path.close();
                canvas.drawPath(path, paint);
            }
            @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); }
            @Override public void setColorFilter(ColorFilter cf) { paint.setColorFilter(cf); }
            @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
        };
    }

    private String formatRendererLabel(String id) {
        if ("opengl".equalsIgnoreCase(id)) return "OpenGL";
        if ("vulkan".equalsIgnoreCase(id)) return "Vulkan";
        return "Auto GPU";
    }

    private void buildUi() {
        rootShell = new LinearLayout(this);
        rootShell.setOrientation(LinearLayout.VERTICAL);
        rootShell.setBackgroundColor(COL_BG);

        rootShell.setOnApplyWindowInsetsListener((v, insets) -> {
            int padL = 0, padR = 0, padT = 0, padB = 0;
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                DisplayCutout cutout = insets.getDisplayCutout();
                if (cutout != null) {
                    padL = cutout.getSafeInsetLeft();
                    padR = cutout.getSafeInsetRight();
                    padT = cutout.getSafeInsetTop();
                    padB = cutout.getSafeInsetBottom();
                }
            }
            v.setPadding(padL, padT, padR, padB);
            return insets;
        });

        LinearLayout banner = new LinearLayout(this);
        banner.setOrientation(LinearLayout.HORIZONTAL);
        banner.setGravity(Gravity.CENTER_VERTICAL);
        banner.setBackgroundColor(Color.parseColor("#2A1B1D"));
        banner.setPadding(dp(16), dp(7), dp(16), dp(7));

        TextView permTxt = new TextView(this);
        permTxt.setText("Storage permission is required to browse visual novel folders.");
        permTxt.setTextColor(Color.parseColor("#E6C2C5"));
        permTxt.setTextSize(12);
        permTxt.setLayoutParams(new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        banner.addView(permTxt);

        Button permBtn = makeFlatButton("Grant", COL_BTN_PRIMARY, COL_BTN_PRIMARY_TEXT, 0, 7, 30, COL_RIPPLE_DARK);
        permBtn.setOnClickListener(v -> requestStoragePermission());
        banner.addView(permBtn);
        permBanner = banner;
        rootShell.addView(banner, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        LinearLayout splitRow = new LinearLayout(this);
        splitRow.setOrientation(LinearLayout.HORIZONTAL);
        rootShell.addView(splitRow, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        // Left pane: Library
        LinearLayout leftPane = new LinearLayout(this);
        leftPane.setOrientation(LinearLayout.VERTICAL);
        leftPane.setBackgroundColor(COL_LEFT_BG);
        leftPane.setPadding(dp(18), dp(14), dp(18), dp(12));
        splitRow.addView(leftPane, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.MATCH_PARENT, 0.47f));

        TextView libTitle = new TextView(this);
        libTitle.setText("Library");
        libTitle.setTextColor(COL_TEXT_PRIMARY);
        libTitle.setTextSize(17);
        libTitle.setTypeface(sansMedium());
        libTitle.setPadding(dp(2), 0, 0, dp(12));
        leftPane.addView(libTitle);

        ScrollView libScroll = new ScrollView(this);
        libScroll.setVerticalScrollBarEnabled(false);
        libraryContainer = new LinearLayout(this);
        libraryContainer.setOrientation(LinearLayout.VERTICAL);
        libraryContainer.setPadding(0, 0, 0, dp(8));
        libScroll.addView(libraryContainer);
        leftPane.addView(libScroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        View divider = new View(this);
        divider.setBackgroundColor(COL_DIVIDER);
        splitRow.addView(divider, new LinearLayout.LayoutParams(
                dp(1), ViewGroup.LayoutParams.MATCH_PARENT));

        // Right pane: Browser and Add & Launch
        LinearLayout rightPane = new LinearLayout(this);
        rightPane.setOrientation(LinearLayout.VERTICAL);
        rightPane.setBackgroundColor(COL_BG);
        splitRow.addView(rightPane, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.MATCH_PARENT, 0.53f));

        LinearLayout rightTopBar = new LinearLayout(this);
        rightTopBar.setOrientation(LinearLayout.HORIZONTAL);
        rightTopBar.setGravity(Gravity.CENTER_VERTICAL);
        rightTopBar.setPadding(0, 0, dp(16), 0);

        backBtn = new ImageButton(this);
        backBtn.setImageDrawable(makeBackChevronDrawable(COL_TEXT_PRIMARY));
        backBtn.setScaleType(ImageView.ScaleType.CENTER_INSIDE);
        backBtn.setContentDescription("Parent folder");
        backBtn.setPadding(0, 0, 0, 0);
        backBtn.setBackground(rippleRounded(COL_LEFT_BG, 0, COL_DIVIDER, dp(1), COL_RIPPLE_LIGHT));
        LinearLayout.LayoutParams backLp = new LinearLayout.LayoutParams(dp(48), dp(46));
        backBtn.setLayoutParams(backLp);
        backBtn.setOnClickListener(v -> {
            File parent = currentDir.getParentFile();
            if (parent != null && parent.canRead()) {
                currentDir = parent;
                saveLastDir();
                refreshBrowser();
            }
        });
        rightTopBar.addView(backBtn);

        pathHeader = new TextView(this);
        pathHeader.setTextColor(COL_TEXT_SECONDARY);
        pathHeader.setTextSize(12);
        pathHeader.setSingleLine(true);
        pathHeader.setEllipsize(TextUtils.TruncateAt.START);
        pathHeader.setPadding(dp(12), dp(6), dp(12), dp(6));
        pathHeader.setLayoutParams(new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        rightTopBar.addView(pathHeader);

        Button scanBtn = makeFlatButton("Scan", COL_BTN_NEUTRAL, COL_TEXT_PRIMARY, COL_BORDER, 9, 36, COL_RIPPLE_LIGHT);
        scanBtn.setTextSize(13);
        scanBtn.setTypeface(sansMedium());
        scanBtn.setPadding(dp(22), 0, dp(22), 0);
        LinearLayout.LayoutParams scanLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, dp(36));
        scanLp.setMargins(0, dp(8), 0, dp(6));
        scanBtn.setLayoutParams(scanLp);
        scanBtn.setOnClickListener(v -> scanFolderSmart(currentDir));
        rightTopBar.addView(scanBtn);

        rightPane.addView(rightTopBar, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        View topHairline = new View(this);
        topHairline.setBackgroundColor(COL_DIVIDER);
        rightPane.addView(topHairline, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, dp(1)));

        ScrollView browserScroll = new ScrollView(this);
        browserScroll.setVerticalScrollBarEnabled(false);
        browserScroll.setPadding(dp(12), dp(8), dp(12), dp(6));
        browserContainer = new LinearLayout(this);
        browserContainer.setOrientation(LinearLayout.VERTICAL);
        browserContainer.setPadding(0, 0, 0, dp(6));
        browserScroll.addView(browserContainer);
        rightPane.addView(browserScroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        FrameLayout bottomFooter = new FrameLayout(this);
        bottomFooter.setPadding(dp(16), dp(8), dp(16), dp(14));

        addLaunchBtn = new Button(this);
        addLaunchBtn.setText("Add & Launch!");
        addLaunchBtn.setAllCaps(false);
        addLaunchBtn.setTextSize(14);
        addLaunchBtn.setTypeface(sansMedium());
        addLaunchBtn.setPadding(dp(28), 0, dp(28), 0);
        addLaunchBtn.setMinimumHeight(dp(44));
        addLaunchBtn.setStateListAnimator(null);
        FrameLayout.LayoutParams alLp = new FrameLayout.LayoutParams(
                dp(216), dp(44), Gravity.CENTER);
        addLaunchBtn.setLayoutParams(alLp);
        addLaunchBtn.setOnClickListener(v -> onAddAndLaunchClicked());
        bottomFooter.addView(addLaunchBtn);

        rightPane.addView(bottomFooter, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        setContentView(rootShell);
    }

    private Button makeFlatButton(
            String text,
            int bgColor,
            int textColor,
            int strokeColor,
            int radiusDp,
            int minHeightDp,
            int rippleColor
    ) {
        Button b = new Button(this);
        b.setText(text);
        b.setAllCaps(false);
        b.setTextColor(textColor);
        b.setTextSize(12);
        b.setTypeface(sansMedium());
        b.setPadding(dp(12), 0, dp(12), 0);
        b.setMinimumWidth(0);
        b.setMinimumHeight(dp(minHeightDp));
        b.setStateListAnimator(null);
        b.setBackground(rippleRounded(bgColor, radiusDp, strokeColor, strokeColor != 0 ? dp(1) : 0, rippleColor));
        return b;
    }

    private boolean hasStoragePermission() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            return Environment.isExternalStorageManager();
        }
        return checkSelfPermission(Manifest.permission.READ_EXTERNAL_STORAGE)
                == PackageManager.PERMISSION_GRANTED;
    }

    private void requestStoragePermission() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            try {
                Intent i = new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION);
                i.setData(Uri.parse("package:" + getPackageName()));
                startActivity(i);
            } catch (Exception e) {
                startActivity(new Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION));
            }
        } else {
            requestPermissions(new String[]{
                    Manifest.permission.READ_EXTERNAL_STORAGE,
                    Manifest.permission.WRITE_EXTERNAL_STORAGE
            }, REQ_STORAGE);
        }
    }

    private void saveLastDir() {
        getSharedPreferences(PREFS, MODE_PRIVATE).edit()
                .putString(KEY_LAST_DIR, currentDir.getAbsolutePath())
                .apply();
    }

    private void refreshAll() {
        permBanner.setVisibility(hasStoragePermission() ? View.GONE : View.VISIBLE);
        refreshLibrary();
        refreshBrowser();
    }

    private List<JSONObject> loadLibrary() {
        List<JSONObject> list = new ArrayList<>();
        String raw = getSharedPreferences(PREFS, MODE_PRIVATE).getString(KEY_LIBRARY, "[]");
        try {
            JSONArray arr = new JSONArray(raw);
            for (int i = 0; i < arr.length(); i++) {
                list.add(arr.getJSONObject(i));
            }
        } catch (Exception ignored) {}
        return list;
    }

    private void saveLibrary(List<JSONObject> list) {
        JSONArray arr = new JSONArray();
        for (JSONObject o : list) arr.put(o);
        getSharedPreferences(PREFS, MODE_PRIVATE).edit()
                .putString(KEY_LIBRARY, arr.toString())
                .apply();
    }

    private void upsertGameEntry(JSONObject entry) {
        List<JSONObject> lib = loadLibrary();
        String path = entry.optString("path");
        lib.removeIf(o -> path.equals(o.optString("path")));
        lib.add(0, entry);
        saveLibrary(lib);
        refreshLibrary();
    }

    private void refreshLibrary() {
        libraryContainer.removeAllViews();
        List<JSONObject> lib = loadLibrary();

        if (lib.isEmpty()) {
            LinearLayout emptyBox = new LinearLayout(this);
            emptyBox.setOrientation(LinearLayout.VERTICAL);
            emptyBox.setBackground(roundedBg(COL_CARD, 12, COL_BORDER, dp(1)));
            emptyBox.setPadding(dp(16), dp(16), dp(16), dp(16));

            TextView et = new TextView(this);
            et.setText("Library is empty");
            et.setTextColor(COL_TEXT_PRIMARY);
            et.setTextSize(14);
            et.setTypeface(sansMedium());
            emptyBox.addView(et);

            TextView es = new TextView(this);
            es.setText("Select a game folder on the right and tap Scan or Add & Launch.");
            es.setTextColor(COL_TEXT_SECONDARY);
            es.setTextSize(12);
            es.setPadding(0, dp(4), 0, 0);
            emptyBox.addView(es);

            libraryContainer.addView(emptyBox);
            return;
        }

        for (JSONObject g : lib) {
            LinearLayout card = new LinearLayout(this);
            card.setOrientation(LinearLayout.VERTICAL);
            card.setBackground(roundedBg(COL_CARD, 12, COL_BORDER, dp(1)));
            card.setPadding(dp(14), dp(12), dp(14), dp(12));
            LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            clp.setMargins(0, 0, 0, dp(10));
            card.setLayoutParams(clp);

            TextView titleView = new TextView(this);
            titleView.setText(g.optString("title", "NeXAS Game"));
            titleView.setTextColor(COL_TEXT_PRIMARY);
            titleView.setTextSize(15);
            titleView.setTypeface(sansMedium());
            titleView.setSingleLine(true);
            titleView.setEllipsize(TextUtils.TruncateAt.END);
            card.addView(titleView);

            String modeTxt = g.optBoolean("cursorMode", false) ? "Cursor" : "Touch";
            String rendTxt = formatRendererLabel(g.optString("renderer", "auto"));
            String spack = g.optString("scriptPack", "");
            String meta = g.optInt("width", 1280) + "x" + g.optInt("height", 720)
                    + "  ·  " + g.optString("encoding", "auto").toUpperCase(Locale.US)
                    + (spack.isEmpty() ? "" : "  ·  " + spack)
                    + "  ·  " + rendTxt
                    + "  ·  " + modeTxt;
            TextView sub = new TextView(this);
            sub.setText(meta);
            sub.setTextColor(COL_TEXT_SECONDARY);
            sub.setTextSize(11);
            sub.setSingleLine(true);
            sub.setEllipsize(TextUtils.TruncateAt.END);
            sub.setPadding(0, dp(3), 0, 0);
            card.addView(sub);

            LinearLayout btnRow = new LinearLayout(this);
            btnRow.setOrientation(LinearLayout.HORIZONTAL);
            btnRow.setPadding(0, dp(12), 0, 0);

            Button playBtn = makeFlatButton("Play", COL_BTN_PRIMARY, COL_BTN_PRIMARY_TEXT, 0, 8, 34, COL_RIPPLE_DARK);
            playBtn.setLayoutParams(new LinearLayout.LayoutParams(0, dp(34), 1f));
            playBtn.setOnClickListener(v -> launchGame(g));
            btnRow.addView(playBtn);

            Button cfgBtn = makeFlatButton("Settings", COL_BTN_NEUTRAL, COL_TEXT_PRIMARY, 0, 8, 34, COL_RIPPLE_LIGHT);
            LinearLayout.LayoutParams mlp = new LinearLayout.LayoutParams(0, dp(34), 1f);
            mlp.setMargins(dp(8), 0, dp(8), 0);
            cfgBtn.setLayoutParams(mlp);
            cfgBtn.setOnClickListener(v -> showGameSettingsDialog(g));
            btnRow.addView(cfgBtn);

            Button delBtn = makeFlatButton("Remove", COL_BTN_NEUTRAL, COL_TEXT_DANGER, 0, 8, 34, COL_RIPPLE_LIGHT);
            delBtn.setLayoutParams(new LinearLayout.LayoutParams(0, dp(34), 1f));
            delBtn.setOnClickListener(v -> {
                List<JSONObject> cur = loadLibrary();
                String path = g.optString("path");
                cur.removeIf(o -> path.equals(o.optString("path")));
                saveLibrary(cur);
                refreshLibrary();
            });
            btnRow.addView(delBtn);

            card.addView(btnRow);
            libraryContainer.addView(card);
        }
    }

    private boolean folderLooksLikeNexas(File dir) {
        if (dir == null || !dir.isDirectory()) return false;
        File[] files = dir.listFiles();
        if (files == null) return false;
        for (File f : files) {
            if (f.isFile()) {
                String low = f.getName().toLowerCase();
                if (low.equals("config.pac") || low.equals("system.pac")
                        || low.equals("system.dat") || low.equals("system.datu8")) {
                    return true;
                }
            }
        }
        return false;
    }

    private void updateAddLaunchButtonStyle() {
        if (currentDirIsNexas) {
            addLaunchBtn.setTextColor(COL_BTN_PRIMARY_TEXT);
            addLaunchBtn.setBackground(rippleRounded(COL_BTN_PRIMARY, 10, 0, 0, COL_RIPPLE_DARK));
        } else {
            addLaunchBtn.setTextColor(COL_TEXT_SECONDARY);
            addLaunchBtn.setBackground(rippleRounded(COL_CARD, 10, COL_BORDER, dp(1), COL_RIPPLE_LIGHT));
        }
    }

    private void refreshBrowser() {
        browserContainer.removeAllViews();
        pathHeader.setText(currentDir.getAbsolutePath());

        File parent = currentDir.getParentFile();
        boolean canUp = parent != null && parent.canRead();
        backBtn.setAlpha(canUp ? 1.0f : 0.32f);
        backBtn.setEnabled(canUp);

        File[] files = currentDir.listFiles();
        if (files == null) {
            currentDirIsNexas = false;
            updateAddLaunchButtonStyle();
            TextView tv = new TextView(this);
            tv.setText("Cannot read directory. Grant storage access above.");
            tv.setTextColor(COL_TEXT_DANGER);
            tv.setTextSize(12);
            tv.setPadding(dp(8), dp(12), dp(8), dp(12));
            browserContainer.addView(tv);
            return;
        }

        List<File> dirs = new ArrayList<>();
        boolean looksLikeNexas = false;
        int pacCount = 0;
        for (File f : files) {
            if (f.isDirectory() && !f.getName().startsWith(".")) {
                dirs.add(f);
            } else if (f.isFile()) {
                String low = f.getName().toLowerCase();
                if (low.endsWith(".pac")) pacCount++;
                if (low.equals("config.pac") || low.equals("system.pac")
                        || low.equals("system.dat") || low.equals("system.datu8")) {
                    looksLikeNexas = true;
                }
            }
        }
        Collections.sort(dirs, (a, b) -> a.getName().compareToIgnoreCase(b.getName()));
        currentDirIsNexas = looksLikeNexas;
        updateAddLaunchButtonStyle();

        if (looksLikeNexas) {
            LinearLayout statusRow = new LinearLayout(this);
            statusRow.setOrientation(LinearLayout.HORIZONTAL);
            statusRow.setGravity(Gravity.CENTER_VERTICAL);
            statusRow.setPadding(dp(10), dp(6), dp(10), dp(10));

            View dot = new View(this);
            dot.setBackground(roundedBg(COL_TEXT_PRIMARY, 4, 0, 0));
            LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams(dp(6), dp(6));
            dlp.setMargins(0, 0, dp(8), 0);
            statusRow.addView(dot, dlp);

            TextView info = new TextView(this);
            info.setText(currentDir.getName() + "  ·  " + pacCount + " archive(s)");
            info.setTextColor(COL_TEXT_PRIMARY);
            info.setTextSize(12);
            info.setTypeface(sansMedium());
            info.setSingleLine(true);
            info.setEllipsize(TextUtils.TruncateAt.END);
            statusRow.addView(info);

            browserContainer.addView(statusRow);
        }

        if (dirs.isEmpty() && !looksLikeNexas) {
            TextView empty = new TextView(this);
            empty.setText("No subfolders");
            empty.setTextColor(COL_TEXT_MUTED);
            empty.setTextSize(12);
            empty.setPadding(dp(10), dp(10), dp(10), dp(10));
            browserContainer.addView(empty);
            return;
        }

        for (File d : dirs) {
            boolean childIsGame = folderLooksLikeNexas(d);

            LinearLayout row = new LinearLayout(this);
            row.setOrientation(LinearLayout.HORIZONTAL);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setBackground(rippleRounded(
                    childIsGame ? COL_ROW_HOVER : Color.TRANSPARENT, 8, 0, 0, COL_RIPPLE_LIGHT));
            row.setPadding(dp(10), dp(10), dp(10), dp(10));
            LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            rlp.setMargins(0, 0, 0, dp(2));
            row.setLayoutParams(rlp);

            ImageView icon = new ImageView(this);
            icon.setImageDrawable(makeFolderIconDrawable(
                    childIsGame ? COL_TEXT_PRIMARY : COL_TEXT_MUTED, childIsGame));
            LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(dp(18), dp(18));
            ilp.setMargins(0, 0, dp(10), 0);
            row.addView(icon, ilp);

            TextView name = new TextView(this);
            name.setText(d.getName());
            name.setTextColor(childIsGame ? COL_TEXT_PRIMARY : Color.parseColor("#C8C8D0"));
            name.setTextSize(13);
            if (childIsGame) {
                name.setTypeface(sansMedium());
            }
            name.setSingleLine(true);
            name.setEllipsize(TextUtils.TruncateAt.END);
            name.setLayoutParams(new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            row.addView(name);

            row.setOnClickListener(v -> {
                currentDir = d;
                saveLastDir();
                refreshBrowser();
            });
            browserContainer.addView(row);
        }
    }

    private JSONObject inspectToEntry(File folder) {
        String rawJson = NativeEngine.nativeInspectFolder(folder.getAbsolutePath());
        try {
            JSONObject info = new JSONObject(rawJson);
            if (!info.optBoolean("valid", false)) {
                return null;
            }
            for (JSONObject existing : loadLibrary()) {
                if (folder.getAbsolutePath().equals(existing.optString("path"))) {
                    existing.put("title", info.optString("title", existing.optString("title", folder.getName())));
                    existing.put("width", info.optInt("width", existing.optInt("width", 1280)));
                    existing.put("height", info.optInt("height", existing.optInt("height", 720)));
                    existing.put("scriptPacks", info.optJSONArray("scriptPacks"));
                    if (!existing.has("renderer")) {
                        existing.put("renderer", "auto");
                    }
                    return existing;
                }
            }
            JSONObject entry = new JSONObject();
            entry.put("path", folder.getAbsolutePath());
            entry.put("title", info.optString("title", folder.getName()));
            entry.put("width", info.optInt("width", 1280));
            entry.put("height", info.optInt("height", 720));
            entry.put("encoding", "auto");
            entry.put("renderer", "auto");
            entry.put("scriptPack", "");
            entry.put("scriptPacks", info.optJSONArray("scriptPacks"));
            entry.put("cursorMode", false);
            entry.put("cursorSpeed", 1.35);
            return entry;
        } catch (Exception e) {
            return null;
        }
    }

    private void scanFolderSmart(File folder) {
        JSONObject direct = inspectToEntry(folder);
        if (direct != null) {
            upsertGameEntry(direct);
            showGameSettingsDialog(direct);
            return;
        }

        File[] children = folder.listFiles();
        int added = 0;
        if (children != null) {
            for (File child : children) {
                if (child.isDirectory() && !child.getName().startsWith(".") && folderLooksLikeNexas(child)) {
                    JSONObject e = inspectToEntry(child);
                    if (e != null) {
                        upsertGameEntry(e);
                        added++;
                    }
                }
            }
        }
        if (added > 0) {
            Toast.makeText(this, "Added " + added + " game(s) to Library", Toast.LENGTH_SHORT).show();
        } else {
            Toast.makeText(this, "No NeXAS game found in this folder", Toast.LENGTH_SHORT).show();
        }
    }

    private void onAddAndLaunchClicked() {
        JSONObject entry = inspectToEntry(currentDir);
        if (entry == null) {
            Toast.makeText(this, "Open a NeXAS game folder first, or tap Scan", Toast.LENGTH_SHORT).show();
            return;
        }
        upsertGameEntry(entry);
        launchGame(entry);
    }

    private void showGameSettingsDialog(JSONObject entry) {
        ScrollView sv = new ScrollView(this);
        LinearLayout lay = new LinearLayout(this);
        lay.setOrientation(LinearLayout.VERTICAL);
        lay.setPadding(dp(20), dp(12), dp(20), dp(10));

        TextView encLbl = new TextView(this);
        encLbl.setText("Text Encoding");
        encLbl.setTextColor(COL_TEXT_SECONDARY);
        encLbl.setTextSize(12);
        lay.addView(encLbl);
        Spinner encSpin = new Spinner(this);
        encSpin.setAdapter(new ArrayAdapter<>(this, android.R.layout.simple_spinner_dropdown_item, ENCODING_LABELS));
        String curEnc = entry.optString("encoding", "auto");
        int encIdx = Arrays.asList(ENCODING_IDS).indexOf(curEnc);
        if (encIdx >= 0) encSpin.setSelection(encIdx);
        lay.addView(encSpin);

        TextView rendLbl = new TextView(this);
        rendLbl.setText("Graphics Renderer");
        rendLbl.setTextColor(COL_TEXT_SECONDARY);
        rendLbl.setTextSize(12);
        rendLbl.setPadding(0, dp(10), 0, 0);
        lay.addView(rendLbl);
        Spinner rendSpin = new Spinner(this);
        rendSpin.setAdapter(new ArrayAdapter<>(this, android.R.layout.simple_spinner_dropdown_item, RENDERER_LABELS));
        String curRend = entry.optString("renderer", "auto");
        int rendIdx = Arrays.asList(RENDERER_IDS).indexOf(curRend);
        if (rendIdx >= 0) rendSpin.setSelection(rendIdx);
        lay.addView(rendSpin);

        List<String> packOpts = new ArrayList<>();
        packOpts.add("Default (PackList order)");
        JSONArray spArr = entry.optJSONArray("scriptPacks");
        if (spArr != null) {
            for (int i = 0; i < spArr.length(); i++) {
                packOpts.add(spArr.optString(i));
            }
        }
        TextView spLbl = new TextView(this);
        spLbl.setText("Script Pack (Patch / Language)");
        spLbl.setTextColor(COL_TEXT_SECONDARY);
        spLbl.setTextSize(12);
        spLbl.setPadding(0, dp(10), 0, 0);
        lay.addView(spLbl);
        Spinner spSpin = new Spinner(this);
        spSpin.setAdapter(new ArrayAdapter<>(this, android.R.layout.simple_spinner_dropdown_item, packOpts));
        String curPack = entry.optString("scriptPack", "");
        int spIdx = packOpts.indexOf(curPack);
        if (spIdx > 0) spSpin.setSelection(spIdx);
        lay.addView(spSpin);

        Switch cursorSwitch = new Switch(this);
        cursorSwitch.setText("Virtual Cursor Trackpad Mode (Off = Touch)");
        cursorSwitch.setTextColor(COL_TEXT_PRIMARY);
        cursorSwitch.setChecked(entry.optBoolean("cursorMode", false));
        cursorSwitch.setPadding(0, dp(12), 0, dp(6));
        lay.addView(cursorSwitch);

        TextView spdLbl = new TextView(this);
        double curSpd = entry.optDouble("cursorSpeed", 1.35);
        spdLbl.setText(String.format(Locale.US, "Cursor Sensitivity: %.2fx", curSpd));
        spdLbl.setTextColor(COL_TEXT_SECONDARY);
        spdLbl.setTextSize(12);
        lay.addView(spdLbl);

        SeekBar spdBar = new SeekBar(this);
        spdBar.setMax(190);
        spdBar.setProgress((int) Math.round((curSpd - 0.60) * 100.0));
        spdBar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override
            public void onProgressChanged(SeekBar sb, int p, boolean fromUser) {
                spdLbl.setText(String.format(Locale.US, "Cursor Sensitivity: %.2fx", 0.60 + p / 100.0));
            }
            @Override public void onStartTrackingTouch(SeekBar sb) {}
            @Override public void onStopTrackingTouch(SeekBar sb) {}
        });
        lay.addView(spdBar);

        sv.addView(lay);

        new AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                .setTitle(entry.optString("title", "Game Settings"))
                .setView(sv)
                .setPositiveButton("Save & Play", (d, w) -> {
                    try {
                        entry.put("encoding", ENCODING_IDS[encSpin.getSelectedItemPosition()]);
                        entry.put("renderer", RENDERER_IDS[rendSpin.getSelectedItemPosition()]);
                        int selSp = spSpin.getSelectedItemPosition();
                        entry.put("scriptPack", selSp > 0 ? packOpts.get(selSp) : "");
                        entry.put("cursorMode", cursorSwitch.isChecked());
                        entry.put("cursorSpeed", 0.60 + spdBar.getProgress() / 100.0);
                        upsertGameEntry(entry);
                        enterImmersiveMode();
                        launchGame(entry);
                    } catch (Exception ignored) {}
                })
                .setNeutralButton("Save", (d, w) -> {
                    try {
                        entry.put("encoding", ENCODING_IDS[encSpin.getSelectedItemPosition()]);
                        entry.put("renderer", RENDERER_IDS[rendSpin.getSelectedItemPosition()]);
                        int selSp = spSpin.getSelectedItemPosition();
                        entry.put("scriptPack", selSp > 0 ? packOpts.get(selSp) : "");
                        entry.put("cursorMode", cursorSwitch.isChecked());
                        entry.put("cursorSpeed", 0.60 + spdBar.getProgress() / 100.0);
                        upsertGameEntry(entry);
                        enterImmersiveMode();
                    } catch (Exception ignored) {}
                })
                .setNegativeButton("Cancel", (d, w) -> enterImmersiveMode())
                .setOnCancelListener(d -> enterImmersiveMode())
                .show();
    }

    private void launchGame(JSONObject entry) {
        Intent i = new Intent(this, GameActivity.class);
        i.putExtra("gameDir", entry.optString("path"));
        i.putExtra("title", entry.optString("title", "NeXAS"));
        i.putExtra("encoding", entry.optString("encoding", "auto"));
        i.putExtra("renderer", entry.optString("renderer", "auto"));
        i.putExtra("scriptPack", entry.optString("scriptPack", ""));
        i.putExtra("cursorMode", entry.optBoolean("cursorMode", false));
        i.putExtra("cursorSpeed", (float) entry.optDouble("cursorSpeed", 1.35));
        startActivity(i);
    }
}
