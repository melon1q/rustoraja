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
        reviews(g);
    }

    private static void reviews(Golden g) {
        String hash = "0123456789abcdefABCDEF".repeat(3).substring(0, 64);
        String[] hashes = {hash, hash.substring(1), hash + "0", hash.substring(1) + "g", ""};
        for (String sha256 : hashes)
            for (int lnmode = -1; lnmode <= 3; lnmode++)
                for (int favorite : new int[] {-1, 0, 63, 255, 256}) {
                    String result;
                    try {
                        var state = new IRReviewState(sha256, lnmode, favorite);
                        result = state.sha256() + ":" + state.lnmode() + ":" + state.favorite();
                    } catch (IllegalArgumentException e) { result = e.getMessage(); }
                    g.line("review_state", sha256, lnmode, favorite, "=", result);
                }
        Double[] levels = {null, 0.0, -0.0, 12.5, -1.0, Double.NaN, Double.POSITIVE_INFINITY};
        // Length of the comment
        Integer[] comments = {null, 0, 4096, 4097}, lnmodes = {null, -1, 0, 2, 3};
        for (String sha256 : hashes)
            for (Double level : levels)
                for (Integer comment : comments)
                    for (int favorite = 0; favorite < 2; favorite++)
                        for (Integer lnmode : lnmodes) {
                            String result;
                            try {
                                var review = new IRReview(sha256, level, comment == null ? null : "c".repeat(comment),
                                        favorite == 0 ? null : new IRFavoriteUpdate(4, true), lnmode);
                                result = review.sha256();
                            } catch (IllegalArgumentException e) { result = e.getMessage(); }
                            g.line("review", sha256, level, comment, favorite, lnmode, "=", result);
                        }
        response(g, "review_unsupported", "-", IRReview.UNSUPPORTED);
        response(g, "review_state_unsupported", "-", IRReviewState.UNSUPPORTED);
    }

    private static void response(Golden g, String name, String message, IRResponse<?> response) {
        g.line(name, message, "=", response.isSucceeded(), response.getMessage(), response.getData(),
                IRSubmissionResponse.isOutcomeUnknown(response));
    }
}
