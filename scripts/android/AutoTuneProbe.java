import ai.onnxruntime.*;
import java.nio.*;
import java.nio.file.*;
import java.util.*;
import org.json.*;

/** Tests real model output against the repository fixture, including dynamic note counts. */
public class AutoTuneProbe {
  public static void main(String[] args) throws Exception {
    OrtEnvironment env=OrtEnvironment.getEnvironment();
    JSONArray cases=new JSONObject(new String(Files.readAllBytes(Paths.get(args[1])), "UTF-8")).getJSONArray("cases");
    for(String mode:new String[]{"cpu","xnnpack"}) {
      System.out.println("BEGIN mode="+mode);
      try(OrtSession.SessionOptions options=new OrtSession.SessionOptions()) {
        options.setIntraOpNumThreads(4);
        options.setMemoryPatternOptimization(false);
        options.setOptimizationLevel(OrtSession.SessionOptions.OptLevel.ALL_OPT);
        options.addConfigEntry("session.intra_op.allow_spinning","0");
        if(mode.equals("xnnpack")) options.addXnnpack(Collections.singletonMap("intra_op_num_threads","4"));
        try(OrtSession session=env.createSession(args[0],options)) {
          for(int ci=0;ci<cases.length();ci++) {
            JSONObject c=cases.getJSONObject(ci);
            int n=c.getJSONArray("feats").length();
            float[] feats=new float[n*12],dur=new float[n]; boolean[] abut=new boolean[n];
            for(int i=0;i<n;i++) {
              for(int j=0;j<12;j++) feats[i*12+j]=(float)c.getJSONArray("feats").getJSONArray(i).getDouble(j);
              dur[i]=(float)Double.longBitsToDouble(Long.parseUnsignedLong(c.getJSONArray("snapped_dur_bits").getString(i),16));
              abut[i]=c.getJSONArray("abut_prev").getBoolean(i);
            }
            Map<String,OnnxTensor> inputs=new LinkedHashMap<>();
            inputs.put("feats",OnnxTensor.createTensor(env,FloatBuffer.wrap(feats),new long[]{1,n,12}));
            inputs.put("dur_ms",OnnxTensor.createTensor(env,FloatBuffer.wrap(dur),new long[]{1,n}));
            inputs.put("abut_prev",OnnxTensor.createTensor(env,new boolean[][]{abut}));
            try(OrtSession.Result result=session.run(inputs)) {
              double worst=0;
              for(int oi=0;oi<2;oi++) {
                FloatBuffer out=((OnnxTensor)result.get(oi)).getFloatBuffer();
                if(out.remaining()!=n*6) throw new AssertionError("wrong output shape");
                JSONArray expected=c.getJSONArray(oi==0?"theta_t":"theta_v");
                for(int i=0;i<n;i++) for(int j=0;j<6;j++) {
                  float v=out.get();
                  if(!Float.isFinite(v)) throw new AssertionError("non-finite theta");
                  worst=Math.max(worst,Math.abs(v-expected.getJSONArray(i).getDouble(j)));
                }
              }
              if(worst>1e-3) throw new AssertionError("theta drift "+worst);
              System.out.println("PASS mode="+mode+" case="+c.getString("name")+" notes="+n+" max_abs_error="+worst);
            } catch (OrtException e) {
              System.out.println("FAIL mode="+mode+" notes="+n+" error="+e.getMessage());
              return;
            } finally {for(OnnxTensor t:inputs.values())t.close();}
          }
        }
      }
    }
  }
}
