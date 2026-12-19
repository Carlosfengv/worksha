#import <CoreML/CoreML.h>

// The caller authenticates the package and serializes initialization. The
// loaded model has no session state. Both encoders use the same cache contract.
static MLModel *encoder;

// Called only under the same Rust lock as open and predict. ARC releases
// the strong reference on the blocking worker.
void worksha_e5_close(void) {
    @autoreleasepool {
        encoder = nil;
    }
}

uint64_t worksha_coreml_version(void) {
    @autoreleasepool {
        NSOperatingSystemVersion v = NSProcessInfo.processInfo.operatingSystemVersion;
        return ((uint64_t)v.majorVersion << 32) | ((uint64_t)v.minorVersion << 16)
            | (uint64_t)v.patchVersion;
    }
}

bool worksha_coreml_compile(const char *source, const char *destination) {
    @autoreleasepool {
        @try {
            NSURL *url = [NSURL fileURLWithFileSystemRepresentation:source
                isDirectory:YES relativeToURL:nil];
            NSURL *target = [NSURL fileURLWithFileSystemRepresentation:destination
                isDirectory:YES relativeToURL:nil];
            NSURL *compiled = [MLModel compileModelAtURL:url error:NULL];
            if (!compiled) return false;
            return [[NSFileManager defaultManager] moveItemAtURL:compiled toURL:target error:NULL];
        } @catch (NSException *exception) {
            return false;
        }
    }
}

unsigned worksha_memory_model_support(void) {
    if (@available(macOS 15.0, *)) return 2;
    if (@available(macOS 13.0, *)) return 1;
    return 0;
}

bool worksha_e5_open(const char *path) {
    @autoreleasepool {
        @try {
            if (@available(macOS 13.0, *)) {
                NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path
                    isDirectory:YES relativeToURL:nil];
                NSURL *compiled = [url.pathExtension isEqualToString:@"mlmodelc"]
                    ? url : [MLModel compileModelAtURL:url error:NULL];
                if (!compiled) return false;
                MLModelConfiguration *config = [MLModelConfiguration new];
                // Single 128-token inputs do not need a GPU execution plan.
                // Specializing one on first use can allocate several GiB.
                config.computeUnits = MLComputeUnitsCPUOnly;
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
