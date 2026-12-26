// SPDX-License-Identifier: GPL-2.0-only
package io.github.csbxd.canopy;

import android.content.Context;
import android.graphics.*;
import android.graphics.drawable.Drawable;
import android.view.View;

/** Small resolution-independent drawings. Coordinates for individual marks use a 24-unit grid. */
final class Art extends Drawable {
    static final int HOME = 0, FILE = 1, SNAP = 2, DEVICE = 3, ADD = 4, IN = 5, OUT = 6, ARROW = 7,
                     HELP = 8, REFRESH = 9, LOCK = 10, STACK = 11, BACK = 12, CHECK = 13, ZIP = 14,
                     EDIT = 15, TRASH = 16, KEEP = 17, SWAP = 18;
    final int kind, color, size;
    Art(int kind, int color, int size) {
        this.kind = kind;
        this.color = color;
        this.size = size;
    }
    public int getIntrinsicWidth() {
        return size;
    }
    public int getIntrinsicHeight() {
        return size;
    }
    public int getOpacity() {
        return PixelFormat.TRANSLUCENT;
    }
    public void setAlpha(int a) {}
    public void setColorFilter(ColorFilter f) {}
    private static void path(Canvas c, Paint p, float... pts) {
        Path q = new Path();
        q.moveTo(pts[0], pts[1]);
        for (int j = 2; j < pts.length; j += 2) q.lineTo(pts[j], pts[j + 1]);
        c.drawPath(q, p);
    }
    public void draw(Canvas c) {
        Rect b = getBounds();
        c.save();
        c.translate(b.left, b.top);
        c.scale(b.width() / 24f, b.height() / 24f);
        Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        p.setStrokeCap(Paint.Cap.ROUND);
        p.setStrokeJoin(Paint.Join.ROUND);
        p.setColor(color);
        p.setStrokeWidth(1.85f);
        p.setStyle(Paint.Style.STROKE);
        switch (kind) {
            case HOME:
                c.drawRoundRect(3, 3, 10, 12, 2, 2, p);
                c.drawRoundRect(14, 3, 21, 8, 2, 2, p);
                c.drawRoundRect(3, 16, 10, 21, 2, 2, p);
                c.drawRoundRect(14, 12, 21, 21, 2, 2, p);
                break;
            case FILE:
                path(c, p, 3, 8, 3, 5, 4, 4, 10, 4, 13, 7, 20, 7, 21, 8, 21, 18, 20, 20, 4, 20, 3, 19, 3,
                        8);
                c.drawLine(4, 10, 20, 10, p);
                break;
            case SNAP:
                c.drawArc(3, 3, 21, 21, 208, 298, false, p);
                path(c, p, 3, 4, 3, 9, 8, 9);
                path(c, p, 12, 7, 12, 12, 16, 14);
                break;
            case DEVICE:
                c.drawRoundRect(5, 2, 19, 22, 3, 3, p);
                c.drawLine(10, 18, 14, 18, p);
                break;
            case ADD:
                c.drawLine(4, 12, 20, 12, p);
                c.drawLine(12, 4, 12, 20, p);
                break;
            case IN:
            case OUT:
                path(c, p, 3, 14, 3, 19, 5, 21, 19, 21, 21, 19, 21, 14);
                c.drawLine(12, 3, 12, 15, p);
                if (kind == IN)
                    path(c, p, 7, 10, 12, 15, 17, 10);
                else
                    path(c, p, 7, 8, 12, 3, 17, 8);
                break;
            case ARROW:
                path(c, p, 9, 6, 15, 12, 9, 18);
                break;
            case HELP:
                c.drawCircle(12, 12, 9, p);
                Path q = new Path();
                q.moveTo(9, 9);
                q.cubicTo(9, 5, 17, 6, 15, 10);
                q.cubicTo(14, 12, 12, 11, 12, 14);
                c.drawPath(q, p);
                c.drawPoint(12, 17, p);
                break;
            case REFRESH:
                c.drawArc(4, 4, 20, 20, 29, 290, false, p);
                path(c, p, 20, 3, 20, 8, 15, 8);
                break;
            case LOCK:
                c.drawRoundRect(5, 10, 19, 21, 3, 3, p);
                c.drawArc(8, 3, 16, 12, 180, 180, false, p);
                c.drawLine(8, 7, 8, 10, p);
                c.drawLine(16, 7, 16, 10, p);
                c.drawLine(12, 14, 12, 17, p);
                break;
            case STACK:
                path(c, p, 2, 7, 12, 2, 22, 7, 12, 12, 2, 7);
                path(c, p, 3, 12, 12, 16, 21, 12);
                path(c, p, 3, 17, 12, 21, 21, 17);
                break;
            case BACK:
                path(c, p, 11, 5, 4, 12, 11, 19);
                c.drawLine(5, 12, 21, 12, p);
                break;
            case CHECK:
                path(c, p, 4, 12, 10, 18, 20, 6);
                break;
            case ZIP:
                path(c, p, 4, 3, 4, 8, 20, 8, 20, 3);
                path(c, p, 4, 21, 4, 16, 20, 16, 20, 21);
                c.drawLine(8, 12, 16, 12, p);
                break;
            case EDIT:
                path(c, p, 4, 16, 16, 4, 20, 8, 8, 20, 3, 21, 4, 16);
                c.drawLine(13, 7, 17, 11, p);
                break;
            case KEEP:
                path(c, p, 5, 21, 5, 4, 6, 3, 18, 3, 19, 4, 19, 21, 12, 16, 5, 21);
                path(c, p, 9, 9, 11, 11, 15, 7);
                break;
            case SWAP:
                path(c, p, 3, 8, 20, 8, 16, 4);
                path(c, p, 21, 16, 4, 16, 8, 20);
                break;
            case TRASH:
                path(c, p, 5, 7, 7, 21, 17, 21, 19, 7);
                path(c, p, 9, 6, 9, 3, 15, 3, 15, 6);
                c.drawLine(3, 6, 21, 6, p);
                c.drawLine(10, 10, 10, 17, p);
                c.drawLine(14, 10, 14, 17, p);
                break;
        }
        c.restore();
    }

    static final class Rings extends Drawable {
        final float d;
        Rings(float density) {
            d = density;
        }
        public void setAlpha(int a) {}
        public void setColorFilter(ColorFilter f) {}
        public int getOpacity() {
            return PixelFormat.TRANSLUCENT;
        }
        public void draw(Canvas c) {
            RectF box = new RectF(getBounds());
            float w = box.width(), h = box.height();
            Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
            Path clip = new Path();
            clip.addRoundRect(box, 24 * d, 24 * d, Path.Direction.CW);
            c.save();
            c.clipPath(clip);
            p.setShader(new LinearGradient(0, 0, w, h, 0xff0f3c34, 0xff226553, Shader.TileMode.CLAMP));
            c.drawRect(box, p);
            p.setShader(null);
            p.setStyle(Paint.Style.STROKE);
            p.setStrokeWidth(d * .9f);
            float cx = w * .91f, cy = h * .26f;
            for (int ring = 1; ring <= 20; ring++) {
                float rad = (ring * 6 + 1) * d;
                Path line = new Path();
                for (int i = 0; i <= 144; i++) {
                    double t = Math.PI * i / 72;
                    double r = rad
                            * (1 + .07 * Math.sin(3 * t - .04 * ring)
                                    + .036 * Math.cos(5 * t + .05 * ring));
                    float x = cx + (float) (r * Math.cos(t)) - .4f * ring * d;
                    float y = cy + (float) (r * .91 * Math.sin(t)) + .25f * ring * d;
                    if (i == 0)
                        line.moveTo(x, y);
                    else
                        line.lineTo(x, y);
                }
                p.setColor(Color.argb(Math.max(9, 87 - ring * 4), 188, 243, 166));
                c.drawPath(line, p);
            }
            p.setStyle(Paint.Style.FILL);
            p.setColor(0xffc5f49f);
            c.drawCircle(cx, cy, 2.7f * d, p);
            c.restore();
        }
    }
    static final class Bar extends View {
        float fraction;
        int bg, fg;
        Bar(Context c, float f, int background, int foreground) {
            super(c);
            fraction = Math.max(0, Math.min(1, f));
            bg = background;
            fg = foreground;
        }
        protected void onDraw(Canvas c) {
            int w = getWidth(), h = getHeight();
            Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
            p.setColor(bg);
            c.drawRoundRect(0, 0, w, h, h / 2f, h / 2f, p);
            if (fraction > 0) {
                p.setColor(fg);
                c.drawRoundRect(0, 0, Math.max(h, fraction * w), h, h / 2f, h / 2f, p);
            }
        }
    }
}
