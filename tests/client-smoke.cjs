// Dependency-free rendering and cross-group save smoke test. A real-browser
// visual/E2E test is separate; this exercises the view logic using DOM stubs.
const assert=require('node:assert/strict'), vm=require('node:vm'), fs=require('node:fs');
const elements=new Map(), listeners={};
function element(id){if(!elements.has(id))elements.set(id,{innerHTML:'',textContent:'',hidden:false,open:false,addEventListener(){},classList:{toggle(){}},showModal(){this.open=true},close(){this.open=false}});return elements.get(id)}
const question=id=>({id,body:'Blir 2027 et godt år?',criteria:'Avtalt fasit',kind:'yesno',options:'[]',tolerance:0,status:'approved',author:'A',judge:'B',judge_id:2,answer:null,outcome:null,evidence:null});
const season=id=>({id,year:2027,phase:'answers',opens:1798585200,locks:1798758000,questions:[question(id)]});
const groups=['Familie','Jobb','Venner'].map((name,i)=>({id:i+1,name,role:'admin',members:[{id:1,name:'A',role:'admin'}],seasons:[season(i+1)]}));
const data={me:{id:1,name:'A',email:'a@example.invalid',reminders:true},groups};
const result=value=>({ok:true,json:async()=>value});
let submitted;
const context=vm.createContext({
 console,URL,URLSearchParams,Intl,Map,Date,setTimeout:()=>1,clearTimeout:()=>{},location:{search:''},history:{replaceState(){}},
 document:{querySelector:element,addEventListener:(name,fn)=>listeners[name]=fn},window:{scrollTo(){},addEventListener(){}},sessionStorage:{getItem:()=>null,setItem(){},removeItem(){}},
 fetch:async(path,opts)=>{if(path==='/api/config')return result({year:2027,google:true});if(path==='/api/dashboard')return result(data);if(path==='/api/answers'){submitted=JSON.parse(opts.body);return result({ok:true})}throw Error(path)}
});
vm.runInContext(fs.readFileSync('static/app.js','utf8'),context);
(async()=>{
 await new Promise(r=>setImmediate(r));
 assert.match(element('#app').innerHTML,/3 ubesvarte spørsmål/);
 vm.runInContext("navigate('answers')",context);
 assert.equal((element('#app').innerHTML.match(/class="card question"/g)||[]).length,3);
 vm.runInContext("state.draft.set(1,'Ja');state.draft.set(2,'Nei');state.draft.set(3,'Ja')",context);
 listeners.click({target:{closest:()=>({dataset:{action:'save-answers'}})}});
 await new Promise(r=>setImmediate(r));
 assert.equal(submitted.answers.length,3);
 vm.runInContext("navigate('group',1)",context);
 assert.match(element('#app').innerHTML,/Familie/);
 vm.runInContext("navigate('results')",context);
 assert.match(element('#app').innerHTML,/Resultatene venter/);
 assert.equal(vm.runInContext("esc('<script>')",context),'&lt;script&gt;');
 console.log('Client smoke test passed');
})().catch(e=>{console.error(e);process.exitCode=1});
