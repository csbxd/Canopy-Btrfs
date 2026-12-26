// SPDX-License-Identifier: GPL-2.0-only
package io.github.csbxd.canopy.power;

import android.app.Instrumentation;
import android.app.Activity;
import android.os.Bundle;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.view.View;
import android.view.ViewGroup;
import android.widget.TextView;
import java.io.File;
import java.io.FileOutputStream;
import java.util.concurrent.atomic.AtomicReference;
import org.json.JSONObject;

/** Separately signed test driver. It cannot invoke the boot receiver. */
public final class Probe extends Instrumentation {
    private String method;
    @Override public void onCreate(Bundle args){
        super.onCreate(args);
        method=args==null?"read":args.getString("exercise","read");
        start();
    }
    private boolean contains(View v, String text) {
        if(v instanceof TextView && ((TextView)v).getText().toString().contains(text))return true;
        if(v instanceof ViewGroup){
            for(int i=0;i<((ViewGroup)v).getChildCount();i++)if(contains(((ViewGroup)v).getChildAt(i),text))return true;
        }
        return false;
    }
    private void render(Bundle out)throws Exception{
        String pkg=getTargetContext().getPackageName();
        Activity a=startActivitySync(new Intent().setClassName(pkg,pkg+".MainActivity").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
        AtomicReference<Bitmap> shot=new AtomicReference<>();
        for(int n=0;n<70 && shot.get()==null;n++){
            waitForIdleSync();
            runOnMainSync(()->{
                ViewGroup root=a.findViewById(android.R.id.content);
                if(!contains(root,"开机恢复实验") ||!contains(root,"测试范围"))return;
                ViewGroup scroll=(ViewGroup)root.getChildAt(0);
                int w=a.getResources().getDisplayMetrics().widthPixels;
                int h=a.getResources().getDisplayMetrics().heightPixels;
                scroll.measure(View.MeasureSpec.makeMeasureSpec(w,View.MeasureSpec.EXACTLY),View.MeasureSpec.makeMeasureSpec(h,View.MeasureSpec.EXACTLY));
                scroll.layout(0,0,w,h);
                View page=scroll.getChildAt(0);
                if(page.getHeight()<=0||page.getWidth()<=0)return;
                Bitmap b=Bitmap.createBitmap(page.getWidth(),page.getHeight(),Bitmap.Config.ARGB_8888);
                Canvas canvas=new Canvas(b);canvas.drawColor(0xfff4f6f1);page.draw(canvas);shot.set(b);
                out.putBoolean("automatic",contains(page,"开机自动"));
                out.putBoolean("local",contains(page,"系统 /data 保持原有格式"));
            });
            if(shot.get()==null)Thread.sleep(80);
        }
        if(shot.get()==null)throw new IllegalStateException("no rendered app view");
        File f=new File(getTargetContext().createDeviceProtectedStorageContext().getCacheDir(),"canopy-power-test.png");
        try(FileOutputStream stream=new FileOutputStream(f)){
            if(!shot.get().compress(Bitmap.CompressFormat.PNG,100,stream))throw new IllegalStateException("capture failed");
        }
        shot.get().recycle();runOnMainSync(a::finish);
    }
    @Override public void onStart(){
        Bundle out=new Bundle();int code=Activity.RESULT_CANCELED;
        try {
            if(!getTargetContext().getPackageName().equals("io.github.csbxd.canopy.power"))
                throw new IllegalStateException("wrong test package");
            JSONObject state;
            switch(method){
                case "view":
                    render(out);
                    state=PowerStore.record(getTargetContext());
                    break;
                case "read":
                    state=PowerStore.record(getTargetContext());
                    break;
                case "init":case "ordinary":case "trial":case "manual":
                    state=PowerStore.invoke(getTargetContext(),method);
                    break;
                default:throw new IllegalArgumentException("only explicit foreground operations allowed");
            }
            out.putString("power",state.getString("status"));
            code=Activity.RESULT_OK;
        }catch(Throwable error){out.putString("failed",error.toString());}
        finish(code,out);
    }
}
