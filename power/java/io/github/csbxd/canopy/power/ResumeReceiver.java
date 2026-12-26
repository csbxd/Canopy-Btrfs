// SPDX-License-Identifier: GPL-2.0-only
package io.github.csbxd.canopy.power;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.util.Log;

/** No service, alarm, reboot API or external command channel. */
public final class ResumeReceiver extends BroadcastReceiver {
    @Override public void onReceive(Context context, Intent intent) {
        String action=intent.getAction();
        if(!Intent.ACTION_LOCKED_BOOT_COMPLETED.equals(action) && !Intent.ACTION_BOOT_COMPLETED.equals(action))return;
        PendingResult result=goAsync();
        Context app=context.getApplicationContext();
        new Thread(()->{
            try {PowerStore.invoke(app,action);}
            catch(Exception e){Log.e("CanopyPower","Local recovery could not finish",e);}
            finally {result.finish();}
        },"CanopyBootRead").start();
    }
}
