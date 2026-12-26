// SPDX-License-Identifier: GPL-2.0-only
package io.github.csbxd.canopy.power;

import android.app.Instrumentation;
import android.app.Activity;
import android.os.Bundle;
import org.json.JSONObject;

/** Separately signed test driver. It cannot invoke the boot receiver. */
public final class Probe extends Instrumentation {
    private String method;
    @Override public void onCreate(Bundle args){
        super.onCreate(args);
        method=args==null?"read":args.getString("exercise","read");
        start();
    }
    @Override public void onStart(){
        Bundle out=new Bundle();int code=Activity.RESULT_CANCELED;
        try {
            if(!getTargetContext().getPackageName().equals("io.github.csbxd.canopy.power"))
                throw new IllegalStateException("wrong test package");
            JSONObject state;
            switch(method){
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
