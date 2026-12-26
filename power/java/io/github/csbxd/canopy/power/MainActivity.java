// SPDX-License-Identifier: GPL-2.0-only
package io.github.csbxd.canopy.power;

import android.app.Activity;
import android.app.AlertDialog;
import android.graphics.*;
import android.graphics.drawable.GradientDrawable;
import android.os.Bundle;
import android.view.*;
import android.widget.*;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.*;

/** All actions affect only this app's own synthetic Btrfs disk. */
public final class MainActivity extends Activity {
    static final int BG=0xfff4f6f1, INK=0xff163b33, MUTE=0xff566c65, TEAL=0xff0b6a55, LIGHT=0xffdeefe7;
    private LinearLayout page;
    private final ExecutorService worker=Executors.newSingleThreadExecutor();
    private boolean busy=false;
    private int dp(int n){return Math.round(n*getResources().getDisplayMetrics().density);}
    private LinearLayout box(LinearLayout parent,int color,int margin,int pad){
        LinearLayout child=new LinearLayout(this);child.setOrientation(LinearLayout.VERTICAL);
        if(color!=0)child.setBackground(shape(color,19));
        child.setPadding(dp(pad),dp(pad),dp(pad),dp(pad));
        LinearLayout.LayoutParams lp=new LinearLayout.LayoutParams(-1,-2);
        lp.topMargin=dp(margin);parent.addView(child,lp);return child;
    }
    private GradientDrawable shape(int color,int radius){
        GradientDrawable d=new GradientDrawable();d.setColor(color);d.setCornerRadius(dp(radius));return d;
    }
    private TextView text(LinearLayout parent,String str,float sp,int color,boolean bold,int margin){
        TextView item=new TextView(this);
        item.setText(str);item.setTextSize(sp);item.setTextColor(color);
        item.setLineSpacing(dp(2),1);item.setIncludeFontPadding(false);
        if(bold)item.setTypeface(Typeface.DEFAULT_BOLD);
        LinearLayout.LayoutParams lp=new LinearLayout.LayoutParams(-1,-2);
        lp.topMargin=dp(margin);parent.addView(item,lp);return item;
    }
    private void button(String label,boolean primary,Runnable run){
        Button b=new Button(this);b.setText(label);b.setTextSize(16);b.setAllCaps(false);
        b.setTextColor(primary?Color.WHITE:TEAL);b.setTypeface(Typeface.DEFAULT_BOLD);
        b.setBackground(shape(primary?TEAL:LIGHT,15));b.setPadding(dp(12),dp(11),dp(12),dp(11));
        b.setOnClickListener(v->{if(!busy)run.run();});
        LinearLayout.LayoutParams lp=new LinearLayout.LayoutParams(-1,-2);
        lp.topMargin=dp(12);page.addView(b,lp);
    }
    private void start(String kind){
        boolean trial="trial".equals(kind);
        new AlertDialog.Builder(this).setTitle(trial?"测试试用失败回退？":"测试写入中断？")
            .setMessage((trial?"将旧快照克隆成试用卷，写入版本 3，暂不确认。":"在原卷同步 256 条记录，再用未同步的 257 条版本替换。")
            +"仅中断独立测试进程。手机不会自动重启，重启后的系统广播会触发一次本地恢复。")
            .setNegativeButton("取消",null).setPositiveButton("开始实验",(d,v)->act(kind)).show();
    }
    private static String kind(String name){return "trial".equals(name)?"试用中断":"写入中断";}
    private void render(JSONObject s,String error){
        page.removeAllViews();
        text(page,"CANOPY     /     BTRFS",13,TEAL,true,8);
        text(page,"开机恢复实验",29,INK,true,9);
        text(page,"手机本地保存 · 无需电脑转交卷数据",14,MUTE,false,5);
        if(error!=null)text(box(page,0xffffeadd,14,15),error,14,0xff8e3d14,false,0);
        String status=s.optString("status","empty");
        boolean empty="empty".equals(status),pending=PowerStore.pending(s);
        JSONObject last=s.optJSONObject("last");
        LinearLayout hero=box(page,0xff113f35,18,20);
        text(hero,"●   "+(pending?"已登记 · "+kind(s.optString("kind")):empty?"独立测试卷":"本地记录"),13,0xffa8e7ce,true,0);
        if(empty){
            text(hero,"首次建立测试卷",23,Color.WHITE,true,12);
            text(hero,"在本应用目录创建稀疏文件，写入三个样本目录和一份只读快照。不会访问个人文件。",14,0xffd8eee7,false,10);
            button("建立实验卷",true,()->act("init"));
        }else if(pending){
            boolean failed="failed".equals(status);
            text(hero,failed?"恢复未完成":"等待手机重新启动",23,Color.WHITE,true,12);
            text(hero,failed?s.optString("error"):"已保存第 "+s.optInt("armed_boot")+" 次开机的记录。重启后先等待系统开机广播，再回来查看结果。",14,0xffd8eee7,false,9);
            button("刷新本机记录",true,()->act(null));
            button("立即手动恢复",false,()->act("manual"));
        }else{
            if(last!=null){
                JSONObject out=last.optJSONObject("result");
                text(hero,(last.optBoolean("automatic")?"开机自动":"手动")+("auto-return".equals(out.optString("action"))?"回退成功":"校验通过"),23,Color.WHITE,true,10);
                text(hero,out.optInt("rows")+" 条可读 · "+last.optLong("duration_ms")+" 毫秒 · 子卷 "+out.optInt("active"),15,0xffd8eee7,false,9);
                text(hero,"启动计数 "+last.optInt("armed_boot")+" → "+last.optInt("recovered_boot")+"    /    "+kind(last.optString("kind")),13,0xffa8e7ce,false,11);
            }else{
                text(hero,"当前卷已就绪",23,Color.WHITE,true,11);
                text(hero,"原卷 256 · 只读快照 257\n每条记录 4 KiB，已同步 256 条。",14,0xffd8eee7,false,9);
            }
            button("测试试用中断",true,()->start("trial"));
            button("测试写入中断",false,()->start("ordinary"));
        }
        LinearLayout scope=box(page,Color.WHITE,16,17);
        text(scope,"测试范围",16,INK,true,0);
        text(scope,"Btrfs 位于应用私有文件中。系统 /data 保持原有格式。开机恢复需要系统交付广播，应用无法在原 ROM 挂载 /data 前运行。",14,MUTE,false,8);
        if(!empty){
            JSONObject latest=last==null?s.optJSONObject("base"):last.optJSONObject("result");
            if(latest!=null){
                text(scope,"逻辑容量约 936 GiB，最近核对时占用 "+String.format(Locale.ROOT,"%.1f",latest.optLong("allocated_bytes")/1048576.0)+" MiB。",13,TEAL,false,8);
            }
            if(last!=null){
                LinearLayout detail=box(page,Color.WHITE,13,17);
                text(detail,"最近一次读回",16,INK,true,0);
                JSONObject out=last.optJSONObject("result"),alt=out.optJSONObject("alternate");
                text(detail,"活动版本 "+out.optInt("version")+" · "+out.optString("compression").toUpperCase(Locale.ROOT)
                    +(alt==null?"":"\n备用卷 "+alt.optInt("id")+" · "+(alt.optBoolean("needs_review")?"写入未完成，请检查":"版本 "+alt.optInt("version")))
                    +"\n文件系统标识和快照核对通过",14,MUTE,false,7);
                JSONObject stamp=out.optJSONObject("kernel_commit");
                if(stamp==null && alt!=null)stamp=alt.optJSONObject("kernel_commit");
                if(stamp!=null&&stamp.optBoolean("verified")&&stamp.optInt("boot_count")==last.optInt("armed_boot"))
                    text(detail,"已读回本轮手机内核的写入标记",14,TEAL,true,6);
                String trigger=last.optString("trigger");
                text(detail,trigger.substring(trigger.lastIndexOf('.')+1),12,TEAL,true,8);
            }
            JSONArray list=s.optJSONArray("history");
            if(list!=null&&list.length()>1){
                LinearLayout h=box(page,Color.WHITE,13,17);
                text(h,"实验历史",16,INK,true,0);
                for(int i=list.length()-1;i>=0;i--){
                    JSONObject row=list.optJSONObject(i);
                    text(h,kind(row.optString("kind"))+"  ·  "+(row.optBoolean("automatic")?"开机自动":"手动")+"  ·  "+row.optJSONObject("result").optInt("rows")+" 条",14,MUTE,false,8);
                }
            }
        }
        text(page,"仅使用合成数据。强行停止应用或禁止自启动会影响开机接收。",12,MUTE,false,16);
    }
    private void act(String command){
        if(busy)return;busy=true;
        if(command!=null){page.removeAllViews();text(page,"正在核对本地测试卷…",20,TEAL,true,30);}
        worker.execute(()->{
            JSONObject result=new JSONObject();String error=null;
            try{result=command==null?PowerStore.record(this):PowerStore.invoke(this,command);}
            catch(Exception e){error=e.getMessage();try{result=PowerStore.record(this);}catch(Exception ignored){}}
            JSONObject state=result;String message=error;
            runOnUiThread(()->{busy=false;if(!isDestroyed())render(state,message);});
        });
    }
    @Override protected void onCreate(Bundle state){
        super.onCreate(state);
        ScrollView scroll=new ScrollView(this);scroll.setBackgroundColor(BG);
        page=new LinearLayout(this);page.setOrientation(LinearLayout.VERTICAL);
        page.setPadding(dp(20),dp(18),dp(20),dp(30));
        scroll.addView(page,new ScrollView.LayoutParams(-1,-2));
        scroll.setOnApplyWindowInsetsListener((v,w)->{
            v.setPadding(w.getSystemWindowInsetLeft(),w.getSystemWindowInsetTop(),w.getSystemWindowInsetRight(),w.getSystemWindowInsetBottom());return w;
        });
        setContentView(scroll);
    }
    @Override protected void onResume(){super.onResume();act(null);}
    @Override protected void onDestroy(){worker.shutdown();super.onDestroy();}
}
