#import <CoreML/CoreML.h>

// The caller authenticates the package and serializes initialization. The
// loaded model has no session state. Core ML manages the compiled scratch URL.
static MLModel *encoder;

bool worksha_e5_open(const char *path) {
    @autoreleasepool {
        @try {
            if (@available(macOS 13.0, *)) {
                NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path
                    isDirectory:YES relativeToURL:nil];
                NSURL *compiled = [MLModel compileModelAtURL:url error:NULL];
                if (!compiled) return false;
                MLModelConfiguration *config = [MLModelConfiguration new];
                encoder = [MLModel modelWithContentsOfURL:compiled configuration:config error:NULL];
                return encoder != nil;
            }
        } @catch (NSException *exception) {
            return false;
        }
        return false;
    }
}

bool worksha_e5_encode(const int32_t ids[128], const int32_t mask[128], float out[384]) {
    @autoreleasepool {
        @try {
            if (!encoder) return false;
            MLMultiArray *tokens = [[MLMultiArray alloc] initWithShape:@[@1, @128]
                dataType:MLMultiArrayDataTypeInt32 error:NULL];
            MLMultiArray *attention = [[MLMultiArray alloc] initWithShape:@[@1, @128]
                dataType:MLMultiArrayDataTypeInt32 error:NULL];
            if (!tokens || !attention) return false;
            for (NSUInteger i = 0; i < 128; i++) {
                tokens[i] = @(ids[i]);
                attention[i] = @(mask[i]);
            }
            MLDictionaryFeatureProvider *input = [[MLDictionaryFeatureProvider alloc]
                initWithDictionary:@{@"input_ids": tokens, @"attention_mask": attention} error:NULL];
            if (!input) return false;
            id<MLFeatureProvider> output = [encoder predictionFromFeatures:input error:NULL];
            MLMultiArray *vector = [output featureValueForName:@"embedding"].multiArrayValue;
            if (vector.count != 384) return false;
            for (NSUInteger i = 0; i < 384; i++) out[i] = vector[i].floatValue;
            return true;
        } @catch (NSException *exception) {
            return false;
        }
    }
}
