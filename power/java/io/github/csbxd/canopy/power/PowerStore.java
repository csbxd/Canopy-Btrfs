// SPDX-License-Identifier: GPL-2.0-only
package io.github.csbxd.canopy.power;

import android.content.Context;
import android.content.Intent;
import android.os.SystemClock;
import android.os.UserManager;
import android.provider.Settings;
import android.system.Os;
import android.system.OsConstants;
import android.util.AtomicFile;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import java.util.concurrent.TimeUnit;
import org.json.*;

/** One local journal. Only explicit UI actions arm an experiment. */
final class PowerStore {
    private final Context context;
    private final File home, image;
    private final AtomicFile journal;
    private final String executable;

    PowerStore(Context supplied) {
        context = supplied.createDeviceProtectedStorageContext();
        home = new File(context.getFilesDir(), "power");
        image = new File(home, "volume.raw");
        journal = new AtomicFile(new File(home,"journal.json"));
        executable = new File(context.getApplicationInfo().nativeLibraryDir, "libcanopy_power.so").getPath();
    }

    private int boot() throws Exception {
        int v = Settings.Global.getInt(context.getContentResolver(), Settings.Global.BOOT_COUNT, -1);
        if(v<0)throw new IOException("系统没有提供启动计数");
        return v;
    }

    private void syncHome() throws Exception {
        FileDescriptor d = Os.open(home.getAbsolutePath(),OsConstants.O_RDONLY,0);
        try { Os.fsync(d); } finally { Os.close(d); }
    }

    private JSONObject read() throws Exception {
        byte[] data;
        try {data = journal.readFully();}
        catch (FileNotFoundException absent) {return new JSONObject().put("status","empty");}
        if(data.length>65536)throw new IOException("实验记录过大");
        JSONObject result = new JSONObject(new String(data, StandardCharsets.UTF_8));
        if (result.getInt("schema")!=1) throw new IOException("无法识别实验记录");
        return result;
    }
    private void save(JSONObject state) throws Exception {
        state.put("schema",1);
        FileOutputStream out=journal.startWrite();
        try {
            out.write(state.toString().getBytes(StandardCharsets.UTF_8));
            out.getFD().sync();
        } catch (Exception failed) {journal.failWrite(out);throw failed;}
        journal.finishWrite(out);
        syncHome();
    }
    private JSONObject nativeCall(int code,String... args) throws Exception {
        ArrayList<String> command=new ArrayList<>();
        command.add(executable); Collections.addAll(command,args);
        Process child=new ProcessBuilder(command).directory(home).redirectErrorStream(true).start();
        try {
            child.getOutputStream().close();
            if (!child.waitFor(7,TimeUnit.SECONDS)) throw new IOException("卷检查超时");
            ByteArrayOutputStream bytes=new ByteArrayOutputStream();
            try(InputStream input=child.getInputStream()){
                byte[] buf=new byte[1024];
                for(int n;(n=input.read(buf))>0;){
                    if(bytes.size()+n>16384)throw new IOException("检查结果过长");
                    bytes.write(buf,0,n);
                }
            }
            String answer=new String(bytes.toByteArray(), StandardCharsets.UTF_8).trim();
            if(child.exitValue()!=code)throw new IOException("检查未完成（"+child.exitValue()+"） "+answer.substring(0,Math.min(160,answer.length())));
            return new JSONObject(answer);
        } finally {
            if(child.isAlive())child.destroyForcibly();
        }
    }
    private void checkFile(JSONObject state) throws Exception {
        if(Os.stat(image.getPath()).st_ino!=state.getLong("inode") || image.length()!=state.getLong("disk_bytes"))
            throw new IOException("存储文件身份改变，已停止自动选择");
    }
    static synchronized JSONObject record(Context c) throws Exception {return new PowerStore(c).read();}
    static synchronized JSONObject invoke(Context c,String op) throws Exception {return new PowerStore(c).perform(op);}
    private JSONObject setup() throws Exception {
        if(!home.isDirectory()&&!home.mkdir()) throw new IOException("创建实验目录失败");
        Os.chmod(home.getPath(),0700);
        File seed=new File(home,"seed.sparse");
        if(!image.exists()) {
            try(InputStream src=context.getAssets().open("seed.sparse");FileOutputStream out=new FileOutputStream(seed)){
                byte[] buf=new byte[8192];
                for(int n;(n=src.read(buf))>0;)out.write(buf,0,n);
                out.getFD().sync();
            }
            Os.chmod(seed.getPath(),0600);
        }
        JSONObject info=nativeCall(0,image.exists()?"inspect":"init");
        if(seed.exists()&&!seed.delete())throw new IOException("无法清理空卷模板");
        JSONObject state=new JSONObject().put("status","ready").put("base",info)
            .put("fsid",info.getString("fsid")).put("original",info.getString("original"))
            .put("inode",info.getLong("inode")).put("disk_bytes",info.getLong("disk_bytes"))
            .put("history",new JSONArray()).put("created_boot",boot());
        save(state);
        return state;
    }
    static boolean pending(JSONObject s) {
        String value=s.optString("status");
        return "arming".equals(value)||"armed".equals(value)||"failed".equals(value);
    }
    private JSONObject perform(String op) throws Exception {
        JSONObject s=read();
        if("empty".equals(s.getString("status"))){
            if("init".equals(op))return setup();
            return s;
        }
        if("ordinary".equals(op)||"trial".equals(op)){
            if(pending(s))throw new IOException("先处理上一次中断");
            checkFile(s);
            int n=boot();
            s.remove("error");s.remove("cut");
            s.put("status","arming").put("kind",op).put("armed_boot",n);
            save(s);
            JSONObject cut=nativeCall(77,op);
            if(!s.getString("fsid").equals(cut.getString("fsid")) || !s.getString("original").equals(cut.getString("original")))
                throw new IOException("卷标识与初始记录不同");
            s.put("cut",cut).put("status","armed");
            save(s);return s;
        }
        if(!pending(s))return s;
        boolean automatic=Intent.ACTION_LOCKED_BOOT_COMPLETED.equals(op)||Intent.ACTION_BOOT_COMPLETED.equals(op);
        if(!automatic&&!"manual".equals(op))throw new IOException("未识别操作");
        int current=boot();
        if(automatic && current<=s.getInt("armed_boot"))return s;
        long start=SystemClock.elapsedRealtime();
        boolean unlocked=context.getSystemService(UserManager.class).isUserUnlocked();
        try{
            checkFile(s);
            JSONObject result=nativeCall(0,"recover",s.getString("fsid"),s.getString("original"));
            checkFile(s);
            if(result.getLong("inode")!=s.getLong("inode") || !result.getString("uuid").equals(s.getString("original")))
                throw new IOException("实际活动卷身份不符");
            JSONObject row=new JSONObject().put("trigger",op).put("automatic",automatic).put("kind",s.getString("kind"))
                .put("armed_boot",s.getInt("armed_boot")).put("recovered_boot",current).put("uptime_ms",start)
                .put("duration_ms",SystemClock.elapsedRealtime()-start).put("user_unlocked",unlocked)
                .put("cut",s.optJSONObject("cut")).put("result",result);
            JSONArray history=s.getJSONArray("history");
            while(history.length()>=12)history.remove(0);
            history.put(row);s.put("status","recovered").put("last",row);s.remove("error");
        }catch(Exception e){
            s.put("status","failed").put("error",e.toString()).put("failed_trigger",op);
        }
        save(s);return s;
    }
}
