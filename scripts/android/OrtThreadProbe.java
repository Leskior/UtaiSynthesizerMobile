import ai.onnxruntime.*;
import java.nio.*;
import java.util.*;

/** Runs a real exported SoVITS voice without installing or touching the user's app. */
public class OrtThreadProbe {
  public static void main(String[] args) throws Exception {
    int threads = Integer.parseInt(args[1]);
    OrtEnvironment env = OrtEnvironment.getEnvironment();
    float[] baseline = null;
    for (String mode : new String[]{"previous", "parallel", "cpu"}) {
      try (OrtSession.SessionOptions options = new OrtSession.SessionOptions()) {
        options.setOptimizationLevel(OrtSession.SessionOptions.OptLevel.ALL_OPT);
        options.setMemoryPatternOptimization(false);
        if (!mode.equals("previous")) {
          options.setIntraOpNumThreads(threads);
          options.addConfigEntry("session.intra_op.allow_spinning", "0");
        }
        if (!mode.equals("cpu")) {
          Map<String, String> xnn = new HashMap<>();
          if (mode.equals("parallel")) xnn.put("intra_op_num_threads", Integer.toString(threads));
          options.addXnnpack(xnn);
        }
        long started = System.nanoTime();
        try (OrtSession session = env.createSession(args[0], options)) {
          System.out.println("SESSION " + mode + " load_ms=" + (System.nanoTime() - started)/1e6 + " inputs=" + session.getInputInfo());
          for (int frames : new int[]{32, 96}) {
            int dim = 768;
            float[] c = new float[dim*frames], f0 = new float[frames], uv = new float[frames], vol = new float[frames], noise = new float[192*frames];
            for (int i=0;i<c.length;i++) c[i] = (float)Math.sin(i*.013)*.2f;
            for (int i=0;i<noise.length;i++) noise[i] = (float)Math.sin(i*.113)*.4f;
            Arrays.fill(f0,220f); Arrays.fill(uv,1f); Arrays.fill(vol,.5f);
            Map<String, OnnxTensor> inputs = new LinkedHashMap<>();
            inputs.put("c",OnnxTensor.createTensor(env,FloatBuffer.wrap(c),new long[]{1,frames,dim}));
            inputs.put("f0",OnnxTensor.createTensor(env,FloatBuffer.wrap(f0),new long[]{1,frames}));
            inputs.put("uv",OnnxTensor.createTensor(env,FloatBuffer.wrap(uv),new long[]{1,frames}));
            inputs.put("vol",OnnxTensor.createTensor(env,FloatBuffer.wrap(vol),new long[]{1,frames}));
            inputs.put("noise",OnnxTensor.createTensor(env,FloatBuffer.wrap(noise),new long[]{1,192,frames}));
            inputs.put("sid",OnnxTensor.createTensor(env,LongBuffer.wrap(new long[]{0}),new long[]{1}));
            try {
              for (int run=0;run<3;run++) {
                started=System.nanoTime();
                long cpu=android.os.Process.getElapsedCpuTime();
                try (OrtSession.Result result=session.run(inputs)) {
                  double wall=(System.nanoTime()-started)/1e6;
                  long cpuMs=android.os.Process.getElapsedCpuTime()-cpu;
                  FloatBuffer buffer=((OnnxTensor)result.get(0)).getFloatBuffer();
                  float[] audio=new float[buffer.remaining()]; buffer.get(audio);
                  double squares=0,diff=0;
                  for(int i=0;i<audio.length;i++) {
                    if(!Float.isFinite(audio[i])) throw new AssertionError("non-finite output");
                    squares+=audio[i]*audio[i];
                    if(frames==96 && baseline!=null) diff+=(audio[i]-baseline[i])*(audio[i]-baseline[i]);
                  }
                  if(squares==0) throw new AssertionError("silent output");
                  double rel=Math.sqrt(diff/Math.max(squares,1e-20));
                  System.out.println("RESULT mode="+mode+" threads="+threads+" frames="+frames+" run="+run+" wall_ms="+wall+" process_cpu_ms="+cpuMs+" avg_busy_cores="+(cpuMs/wall)+" samples="+audio.length+" rms="+Math.sqrt(squares/audio.length)+" relative_rmse="+rel);
                  if(frames==96 && run==2 && mode.equals("previous")) baseline=audio;
                  // Graph RNG advances once per call: compare the same call index in each session.
                  if(frames==96 && run==2 && baseline!=null && rel>.01) throw new AssertionError("output changed >1% RMS");
                }
              }
            } finally { for(OnnxTensor t:inputs.values()) t.close(); }
          }
        }
      }
    }
    System.out.println("PASS real SoVITS graph, finite nonzero outputs, <=1% relative RMS drift");
  }
}
