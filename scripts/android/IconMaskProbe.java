// Run with Android app_process, not a desktop renderer. Checks the APK's compiled drawables.
import android.content.res.AssetManager;
import android.content.res.Configuration;
import android.content.res.Resources;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PorterDuff;
import android.graphics.PorterDuffXfermode;
import android.graphics.RectF;
import android.graphics.drawable.AdaptiveIconDrawable;
import android.graphics.drawable.Drawable;
import android.util.DisplayMetrics;
import java.io.File;
import java.io.FileOutputStream;
import org.json.JSONArray;
import org.json.JSONObject;

public final class IconMaskProbe {
    private static void save(Bitmap image, File file) throws Exception {
        try (FileOutputStream output = new FileOutputStream(file)) {
            image.compress(Bitmap.CompressFormat.PNG, 100, output);
        }
    }

    private static Path mask(String kind, int size) {
        Path path = new Path();
        if (kind.equals("circle")) {
            path.addCircle(size / 2f, size / 2f, size / 2f, Path.Direction.CW);
        } else if (kind.equals("rounded-square")) {
            path.addRoundRect(new RectF(0, 0, size, size), size * .22f, size * .22f, Path.Direction.CW);
        } else if (kind.equals("teardrop")) {
            float round = size * .5f, corner = size * .08f;
            path.addRoundRect(new RectF(0, 0, size, size), new float[]{round, round, round, round, corner, corner, round, round}, Path.Direction.CW);
        } else {
            for (int i = 0; i <= 720; i++) {
                double angle = i * Math.PI / 360, x = Math.cos(angle), y = Math.sin(angle);
                float px = (float) (size * (.5 + .5 * Math.copySign(Math.sqrt(Math.abs(x)), x)));
                float py = (float) (size * (.5 + .5 * Math.copySign(Math.sqrt(Math.abs(y)), y)));
                if (i == 0) path.moveTo(px, py); else path.lineTo(px, py);
            }
            path.close();
        }
        return path;
    }

    public static void main(String[] args) throws Exception {
        AssetManager assets = AssetManager.class.getDeclaredConstructor().newInstance();
        AssetManager.class.getMethod("addAssetPath", String.class).invoke(assets, args[0]);
        DisplayMetrics metrics = new DisplayMetrics();
        metrics.setToDefaults();
        metrics.densityDpi = 160;
        metrics.density = metrics.scaledDensity = 1;
        Resources resources = new Resources(assets, metrics, new Configuration());
        int id = resources.getIdentifier("ic_launcher", "mipmap", "com.utaisynthesizer.app");
        if (id == 0) throw new IllegalStateException("Launcher resource missing");
        Drawable icon = resources.getDrawable(id, null);
        if (!(icon instanceof AdaptiveIconDrawable)) throw new IllegalStateException("Not an adaptive icon");
        File directory = new File(args[1]);
        directory.mkdirs();
        JSONArray results = new JSONArray();
        int background = Color.rgb(29, 36, 34);
        for (int size : new int[]{48, 72, 108, 192}) {
            Bitmap nativeImage = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888);
            icon.setBounds(0, 0, size, size);
            icon.draw(new Canvas(nativeImage));
            save(nativeImage, new File(directory, args[2] + "-native-" + size + ".png"));

            // AdaptiveIconDrawable expands each layer by 25% on all sides before applying its mask.
            // Use a larger canvas so artwork clipped off the final icon is still counted.
            int margin = size / 2;
            Bitmap foreground = Bitmap.createBitmap(size * 2, size * 2, Bitmap.Config.ARGB_8888);
            Drawable art = ((AdaptiveIconDrawable) icon).getForeground();
            art.setBounds(margin - size / 4, margin - size / 4, margin + size * 5 / 4, margin + size * 5 / 4);
            art.draw(new Canvas(foreground));
            for (String kind : new String[]{"circle", "rounded-square", "squircle", "teardrop"}) {
                Bitmap maskImage = Bitmap.createBitmap(size * 2, size * 2, Bitmap.Config.ARGB_8888);
                Canvas maskCanvas = new Canvas(maskImage);
                maskCanvas.translate(margin, margin);
                Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
                paint.setColor(Color.WHITE);
                maskCanvas.drawPath(mask(kind, size), paint);
                int artworkPixels = 0, clippedPixels = 0;
                for (int y = 0; y < size * 2; y++) for (int x = 0; x < size * 2; x++) {
                    int color = foreground.getPixel(x, y);
                    int difference = Math.abs(Color.red(color) - 29) + Math.abs(Color.green(color) - 36) + Math.abs(Color.blue(color) - 34);
                    if (Color.alpha(color) > 128 && difference > 60) {
                        artworkPixels++;
                        if (Color.alpha(maskImage.getPixel(x, y)) < 250) clippedPixels++;
                    }
                }
                Bitmap rendered = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888);
                Canvas canvas = new Canvas(rendered);
                canvas.drawColor(background);
                canvas.drawBitmap(foreground, -margin, -margin, null);
                paint.setXfermode(new PorterDuffXfermode(PorterDuff.Mode.DST_IN));
                canvas.drawBitmap(maskImage, -margin, -margin, paint);
                save(rendered, new File(directory, args[2] + "-" + kind + "-" + size + ".png"));
                results.put(new JSONObject().put("size", size).put("mask", kind).put("artworkPixels", artworkPixels).put("clippedPixels", clippedPixels));
            }
        }
        System.out.println(new JSONObject().put("label", args[2]).put("cases", results).toString(2));
    }
}
