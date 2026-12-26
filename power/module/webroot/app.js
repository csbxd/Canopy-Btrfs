// SPDX-License-Identifier: GPL-2.0-only
// Closed set of commands for the official KernelSU module WebUI bridge.
// There is no path, argument, command, URL or script supplied by page input.
(() => {
  "use strict";
  const el = id => document.getElementById(id);
  const calls = Object.freeze({
    refresh: "if [ -d /data/adb/canopy-native-lab ]; then /data/adb/modules/canopy_native_lab/controller native status; else echo '{\"status\":\"empty\"}'; fi",
    init: "/data/adb/modules/canopy_native_lab/controller native init",
    trial: "/data/adb/modules/canopy_native_lab/controller native trial",
    ordinary: "/data/adb/modules/canopy_native_lab/controller native ordinary"
  });
  const questions = {
    init: ["建立实验卷？","在模块专用目录创建稀疏卷和只读基线快照。"],
    trial: ["准备一次未确认试用？","从基线克隆版本 3，暂不接受。下次启动应回到版本 2，并保留试用卷。"],
    ordinary: ["准备一次普通写入？","在原卷同步 256 条记录，随后写入未同步的替换版本。不发起快照回退。"]
  };
  let id=0, working=false, pending=null;
  function execute(op) {
    return new Promise((resolve,reject) => {
      if(!Object.hasOwn(calls,op) || typeof window.ksu?.exec!=="function"){
        reject(new Error("请在 KernelSU 管理器内打开此模块。"));return;
      }
      const name="canopyNativeResult"+(++id);
      const timer=setTimeout(()=>{delete window[name];reject(new Error("等待超时。请刷新记录，不要连续发起写入。"));},24000);
      window[name]=(code,out,err)=>{
        clearTimeout(timer);delete window[name];
        if(Number(code)!==0){reject(new Error(String(err||"控制器未完成操作").slice(0,240)));return;}
        try {resolve(JSON.parse(String(out).trim().split("\n").pop()));}
        catch {reject(new Error("返回记录不完整，未确认结果。"));}
      };
      try {window.ksu.exec(calls[op],"{}",name);}
      catch(e){clearTimeout(timer);delete window[name];reject(e);}
    });
  }
  function card(a,b,c) {
    el("label").textContent=a;el("headline").textContent=b;el("description").textContent=c;
  }
  function fact(name,value) {
    const d=document.createElement("div"),s=document.createElement("span"),v=document.createElement("b");
    d.className="fact";s.textContent=name;v.textContent=value;d.append(s,v);el("facts").append(d);
  }
  function render(s) {
    el("facts").replaceChildren();
    const empty=s.status==="empty";
    if(!empty && s.schema!=="canopy-native-1")throw new Error("未识别实验记录。");
    const ready=["complete","ready"].includes(s.status);
    if(empty)card("尚未初始化","独立测试卷","首次使用只创建本模块自己的数据，无需导入手机文件。");
    else if(s.status==="pending"){
      card("等待下一次系统启动",s.kind==="trial"?"已登记试用回退":"已登记普通写入","重启后，在 Android 启动应用前核对本地卷。普通重启可检查自动流程，不代表发生了断电。");
      if(s.ready){fact("提交记录",s.ready.committed+" 条");fact("中断前子卷","#"+s.ready.id);}
    }else if(s.status==="ready"){
      card("原生驱动已就绪","可以进行实验","基线快照已保存，原卷为版本 2。");
      fact("原卷","#256");fact("只读快照","#257");
    }else if(s.status==="complete"){
      const r=s.last;
      const ok=r&&r.native_driver&&r.verified_mount&&r.proof_matched&&r.different_boot&&r.snapshot_verified;
      card("第 "+s.sequence+" 轮 · "+(r.mode==="trial"?"试用中断":"普通写入"),
        ok?(r.action==="auto-return"?"已自动回到原卷":"原卷通过校验"):"需要检查上次写入",
        "子卷 "+r.active_before+" → "+r.active_after+"。"+
        (ok?"已核对原生写入标记、活动根和只读快照。":"上次实验可能在准备完成前中断，不能判为通过。"));
      fact("读回记录",r.records+" 条");fact("恢复核对",r.elapsed_ms+" ms");
      fact("内核开机计时",(r.uptime_ms/1000).toFixed(3)+" s");fact("当前子卷","#"+r.active_after);
      if(r.alternate)fact("备用子卷 #"+r.alternate.id,r.alternate.verified?"版本 "+r.alternate.version:"需检查");
      fact("已分配空间",(r.allocated_bytes/1048576).toFixed(1)+" MiB");
    }else {throw new Error("未知阶段，未执行写操作。");}
    el("init").hidden=!empty;el("trial").hidden=el("ordinary").hidden=!ready;
    el("buttons").hidden=!ready&&!empty;
  }
  async function run(op){
    if(working)return;
    working=true;el("buttons").hidden=true;el("err").hidden=true;el("refresh").disabled=true;
    try{
      if(op!=="refresh"){
        el("facts").replaceChildren();
        card("仅限测试卷",op==="init"?"正在初始化":"正在登记本轮实验",op==="init"?"正在创建并核对只读快照。":"约需 15 秒，控制器随后会卸载测试卷。完成后可自行重启检查开机恢复。");
        await execute(op);
      }
      render(await execute("refresh"));
    }catch(e){
      el("facts").replaceChildren();
      card("已停止","未取得完整记录","请检查驱动和模块状态，保留原卷。");
      el("err").textContent=String(e.message||e);
      el("err").hidden=false;
    }finally{working=false;el("refresh").disabled=false;}
  }
  for(const op of ["init","trial","ordinary"]){
    el(op).addEventListener("click",()=>{
      if(working||el(op).hidden||el("buttons").hidden)return;
      pending=op;[el("prompt").textContent,el("detail").textContent]=questions[op];el("confirm").showModal();
    });
  }
  el("no").onclick=()=>{pending=null;el("confirm").close();};
  el("yes").onclick=()=>{
    const choice=pending;pending=null;el("confirm").close();
    if(choice)run(choice);
  };
  el("confirm").oncancel=()=>{pending=null;};
  el("refresh").onclick=()=>run("refresh");
  run("refresh");
})();
