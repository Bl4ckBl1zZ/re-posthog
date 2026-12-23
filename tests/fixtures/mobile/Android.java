// Makes `android.json`: what the real core of posthog-android sends for a recorded app, with its headers,
// and for one of Flutter, whose plugin uses the same core.
// The core runs on any JVM. The part that takes pictures of the screen does not, so what it would hand
// to the core is built here, in the order of `PostHogReplayIntegration.kt`. See README.md.
import com.posthog.PostHog;
import com.posthog.PostHogConfig;
import com.posthog.PostHogInterface;
import com.posthog.internal.replay.*;
import com.sun.net.httpserver.HttpServer;
import java.awt.Color;
import java.awt.image.BufferedImage;
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.lang.reflect.Constructor;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.*;
import java.util.concurrent.*;
import java.util.zip.GZIPInputStream;
import javax.imageio.ImageIO;

public class Android {
    static final long START = 1_767_225_600_000L;
    static final String ANDROID = "0197c5a0-0000-7000-a000-00000000a001";
    static final String FLUTTER = "0197c5a0-0000-7000-a000-00000000a002";
    static final int[] SCREEN = {0, 0, 360, 800};

    static String picture(Color color, String kind) throws Exception {
        boolean clear = kind.equals("png");
        var image = new BufferedImage(18, 40, clear ? BufferedImage.TYPE_INT_ARGB : BufferedImage.TYPE_INT_RGB);
        for (int x = 0; x < 18; x++) for (int y = 0; y < 40; y++) image.setRGB(x, y, color.getRGB());
        var bytes = new ByteArrayOutputStream();
        ImageIO.write(image, kind, bytes);
        return "data:image/" + kind + ";base64," + Base64.getEncoder().encodeToString(bytes.toByteArray());
    }

    static RRWireframe shot(int id, int[] at, String picture) {
        return new RRWireframe(id, at[0], at[1], at[2], at[3], "screenshot", picture);
    }

    static RREvent change(long at, List<RRMutatedNode> adds, List<RRRemovedNode> removes, List<RRMutatedNode> updates) {
        return new RRIncrementalSnapshotEvent(new RRIncrementalMutationData(adds, removes, updates, RRIncrementalSource.Mutation), at);
    }

    static RREvent touch(long at, int finger, RRMouseInteraction type) {
        var data = new RRIncrementalMouseInteractionData(finger, type, 180, 400, RRIncrementalSource.MouseInteraction, 2, null);
        return new RRIncrementalMouseInteractionEvent(data, at);
    }

    static void record(PostHogInterface posthog, String session, RREvent... events) {
        // The session is that of the phone. Here it is given, so that the file has the same each time.
        Map<String, Object> properties = new HashMap<>();
        properties.put("$snapshot_data", List.of(events));
        properties.put("$snapshot_source", "mobile");
        properties.put("$session_id", session);
        posthog.capture("$snapshot", null, properties, null, null, null, null, null);
    }

    static PostHogInterface client(int port, String name, String version) throws Exception {
        Constructor<?> make = Arrays.stream(PostHogConfig.class.getConstructors())
            .max(Comparator.comparingInt(Constructor::getParameterCount)).get();
        var values = new Object[make.getParameterCount()];
        for (int i = 0; i < values.length; i++) {
            var type = make.getParameterTypes()[i];
            values[i] = type == boolean.class ? (Object) false : type == int.class ? (Object) 0 : null;
        }
        values[0] = "phc_mobilefixture";
        values[1] = "http://127.0.0.1:" + port;
        // Kotlin's defaults for all but the first two.
        values[values.length - 2] = -4;
        var config = (PostHogConfig) make.newInstance(values);
        config.setPreloadFeatureFlags(false);
        config.setSessionReplay(true);
        config.setFlushAt(1000);
        config.setSdkName(name);
        config.setSdkVersion(version);
        config.setStoragePrefix(Files.createTempDirectory("posthog").toString());
        config.setReplayStoragePrefix(Files.createTempDirectory("posthog").toString());
        var posthog = PostHog.Companion.with(config);
        posthog.identify("ann", null, null, null);
        return posthog;
    }

    static void send(PostHogInterface posthog, BlockingQueue<String> requests, List<String> all) throws Exception {
        String one = null;
        for (int turn = 0; turn < 20 && one == null; turn++) {
            posthog.flush();
            one = requests.poll(1, TimeUnit.SECONDS);
        }
        for (; one != null; one = requests.poll(2, TimeUnit.SECONDS)) all.add(one);
        posthog.close();
    }

    public static void main(String[] arguments) throws Exception {
        var requests = new LinkedBlockingQueue<String>();
        var server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        server.createContext("/", exchange -> {
            var body = exchange.getRequestBody().readAllBytes();
            var headers = exchange.getRequestHeaders();
            if ("gzip".equals(headers.getFirst("Content-Encoding"))) {
                body = new GZIPInputStream(new ByteArrayInputStream(body)).readAllBytes();
            }
            var path = exchange.getRequestURI().toString();
            if (path.startsWith("/s")) {
                requests.add("{\"path\": \"" + path + "\", \"user_agent\": \"" + headers.getFirst("User-Agent")
                    + "\", \"content_type\": \"" + headers.getFirst("Content-Type") + "\", \"content_encoding\": \""
                    + headers.getFirst("Content-Encoding") + "\",\n \"body\": " + new String(body, StandardCharsets.UTF_8) + "}");
            }
            exchange.sendResponseHeaders(200, 2);
            exchange.getResponseBody().write("{}".getBytes());
            exchange.close();
        });
        server.start();

        var posthog = client(server.getAddress().getPort(), "posthog-android", "4.5.0");
        var red = picture(new Color(200, 30, 30), "jpeg");
        var blue = picture(new Color(30, 30, 200), "jpeg");
        var green = picture(new Color(30, 160, 30), "jpeg");
        var dim = picture(new Color(0, 0, 0, 150), "png");
        int[] dialog = {40, 300, 280, 200};

        // `snapshotEvents`: a screen, a change of it, and another window in its place.
        record(posthog, ANDROID, new RRMetaEvent(360, 800, START, "MainActivity"),
            new RRFullSnapshotEvent(List.of(shot(101, SCREEN, red)), 0, 0, START));
        record(posthog, ANDROID, touch(START + 1000, 0, RRMouseInteraction.TouchStart), touch(START + 1010, 1, RRMouseInteraction.TouchStart),
            touch(START + 1100, 1, RRMouseInteraction.TouchEnd), touch(START + 1110, 0, RRMouseInteraction.TouchEnd));
        record(posthog, ANDROID, change(START + 2000, null, null, List.of(new RRMutatedNode(shot(101, SCREEN, blue), null))),
            new RRCustomEvent("keyboard", Map.of("open", true, "height", 300), START + 2100));
        // `PostHogLogCatIntegration` and `PostHogOkHttpInterceptor`.
        record(posthog, ANDROID, new RRPluginEvent("rrweb/console@1",
            Map.of("level", "error", "payload", List.of("Basket: The basket is broken")), START + 2500));
        record(posthog, ANDROID, new RRPluginEvent("rrweb/network@1", Map.of("requests", List.of(new TreeMap<>(Map.of(
            "responseStatus", 503, "transferSize", 2, "name", "https://shop.example/basket", "method", "POST",
            "timestamp", START + 2600, "duration", 40, "initiatorType", "fetch", "entryType", "resource")))), START + 2640));
        record(posthog, ANDROID, change(START + 4000, List.of(new RRMutatedNode(shot(202, SCREEN, green), null)),
            List.of(new RRRemovedNode(101, null)), null),
            new RRCustomEvent("keyboard", Map.of("open", false), START + 4100));
        // `captureScene`: a dialog over a darkened screen.
        record(posthog, ANDROID, new RRMetaEvent(360, 800, START + 6000, "MainActivity"), new RRFullSnapshotEvent(
            List.of(shot(202, SCREEN, green), shot(10_000_000, SCREEN, dim), shot(303, dialog, blue)), 0, 0, START + 6000));
        record(posthog, ANDROID, touch(START + 8000, 0, RRMouseInteraction.TouchStart), touch(START + 8100, 0, RRMouseInteraction.TouchEnd));

        var all = new ArrayList<String>();
        send(posthog, requests, all);
        // `SnapshotSender.kt` of posthog_flutter: every picture is a whole screen, and can have more pixels than it.
        posthog = client(server.getAddress().getPort(), "posthog-flutter", "6.7.0");
        record(posthog, FLUTTER, new RRMetaEvent(360, 800, START, "/basket"));
        record(posthog, FLUTTER, new RRFullSnapshotEvent(List.of(shot(1, SCREEN, red)), 0, 0, START + 100));
        record(posthog, FLUTTER, new RRFullSnapshotEvent(List.of(shot(1, SCREEN, green)), 0, 0, START + 3000));
        send(posthog, requests, all);
        Files.writeString(Path.of(arguments[0]), "[" + String.join(",\n", all) + "]\n");
        System.out.println(all.size() + " requests");
        System.exit(all.size() == 2 ? 0 : 1);
    }
}
