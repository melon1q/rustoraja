package bms.player.beatoraja.ir;

import bms.player.beatoraja.Golden;

public final class IRGolden {
    public static void write(Golden g) {
        int[] flags = {Integer.MIN_VALUE, -32, -1, 64, 128, Integer.MAX_VALUE};
        for (int i = 0; i < 40 + flags.length; i++) {
            int flag = i < 40 ? i : flags[i - 40];
            boolean valid = true;
            try { new IRFavoriteUpdate(flag, true); } catch (IllegalArgumentException e) { valid = false; }
            g.line("favorite", flag, "=", valid);
        }
        for (String message : new String[] {null, "", "failed"}) {
            response(g, "simple_ok", message, new SimpleIRResponse<>(true, message, 5));
            response(g, "simple_failed", message, new SimpleIRResponse<Integer>(false, message, null));
            response(g, "submission", message, IRSubmissionResponse.unknown(message));
        }
    }

    private static void response(Golden g, String name, String message, IRResponse<?> response) {
        g.line(name, message, "=", response.isSucceeded(), response.getMessage(), response.getData(),
                IRSubmissionResponse.isOutcomeUnknown(response));
    }
}
